// Windows calls used by LLM Manager. Compiled by Add-Type with the C# 5 compiler of .NET Framework: no newer syntax.
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace LlmManager
{
    public class ProcessEntry { public int Id; public string Path; }

    // Lists running programs. Only new process ids are opened, so a scan costs next to nothing.
    public class ProcessWatch
    {
        [DllImport("psapi.dll", SetLastError = true)] static extern bool EnumProcesses([Out] int[] ids, int size, out int needed);
        [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(int access, bool inherit, int id);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool QueryFullProcessImageName(IntPtr h, int flags, StringBuilder name, ref int size);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

        Dictionary<int, ProcessEntry> known = new Dictionary<int, ProcessEntry>();

        public static string PathOf(int id)
        {
            IntPtr h = OpenProcess(0x1000 /* QUERY_LIMITED_INFORMATION: also allowed for processes guarded by an anti-cheat */, false, id);
            if (h == IntPtr.Zero) return null;
            try
            {
                StringBuilder sb = new StringBuilder(1024);
                int size = sb.Capacity;
                return QueryFullProcessImageName(h, 0, sb, ref size) ? sb.ToString() : null;
            }
            finally { CloseHandle(h); }
        }

        public ProcessEntry[] Scan()
        {
            int[] ids = new int[4096];
            int needed;
            if (!EnumProcesses(ids, ids.Length * 4, out needed)) return new ProcessEntry[0];
            Dictionary<int, ProcessEntry> next = new Dictionary<int, ProcessEntry>();
            for (int i = 0; i < needed / 4; i++)
            {
                ProcessEntry e;
                if (!known.TryGetValue(ids[i], out e)) { e = new ProcessEntry(); e.Id = ids[i]; e.Path = PathOf(ids[i]); }
                next[ids[i]] = e;
            }
            known = next;
            ProcessEntry[] all = new ProcessEntry[next.Count];
            next.Values.CopyTo(all, 0);
            return all;
        }
    }

    // Fallback for games outside the known folders: a program that covers a whole monitor and keeps the 3D engine busy.
    public static class Fullscreen
    {
        [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }
        [StructLayout(LayoutKind.Sequential)] struct MONITORINFO { public int Size; public RECT Monitor; public RECT Work; public int Flags; }
        [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
        [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr w, out int id);
        [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out RECT r);
        [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr w, int flags);
        [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr m, ref MONITORINFO info);

        public static int ProcessId()
        {
            IntPtr w = GetForegroundWindow();
            if (w == IntPtr.Zero || w == GetShellWindow()) return 0;
            RECT r;
            if (!GetWindowRect(w, out r)) return 0;
            MONITORINFO mi = new MONITORINFO();
            mi.Size = Marshal.SizeOf(typeof(MONITORINFO));
            if (!GetMonitorInfo(MonitorFromWindow(w, 2), ref mi)) return 0;
            if (r.Left > mi.Monitor.Left || r.Top > mi.Monitor.Top || r.Right < mi.Monitor.Right || r.Bottom < mi.Monitor.Bottom) return 0;
            int id;
            GetWindowThreadProcessId(w, out id);
            return id;
        }

        // Average load of the 3D engine by one process over the given time, in percent.
        public static Task<double> Measure3D(int id, int seconds)
        {
            return Task.Run(() =>
            {
                string prefix = "pid_" + id + "_";
                List<PerformanceCounter> counters = new List<PerformanceCounter>();
                foreach (string name in new PerformanceCounterCategory("GPU Engine").GetInstanceNames())
                    if (name.StartsWith(prefix) && name.EndsWith("engtype_3D"))
                        counters.Add(new PerformanceCounter("GPU Engine", "Utilization Percentage", name, true));
                try
                {
                    foreach (PerformanceCounter c in counters) c.NextValue();
                    Thread.Sleep(seconds * 1000);
                    double sum = 0;
                    foreach (PerformanceCounter c in counters) sum += c.NextValue();
                    return sum;
                }
                finally { foreach (PerformanceCounter c in counters) c.Dispose(); }
            });
        }
    }

    // Runs llama-swap inside a job object: when LLM Manager ends for any reason, Windows ends llama-swap and the models too.
    public class OwnedProcess
    {
        [StructLayout(LayoutKind.Sequential)] struct BASIC { public long A, B; public uint LimitFlags; public UIntPtr C, D; public uint E; public UIntPtr F; public uint G, H; }
        [StructLayout(LayoutKind.Sequential)] struct IO { public ulong A, B, C, D, E, F; }
        [StructLayout(LayoutKind.Sequential)] struct EXTENDED { public BASIC Basic; public IO Io; public UIntPtr A, B, C, D; }
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateJobObject(IntPtr attrs, string name);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int cls, ref EXTENDED info, int size);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
        [DllImport("kernel32.dll")] static extern bool TerminateJobObject(IntPtr job, uint code);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

        IntPtr job;
        Process process;
        StreamWriter log;
        readonly object gate = new object();

        public OwnedProcess(string exe, string arguments, string workDir, string logFile, string envName, string envValue)
        {
            job = CreateJobObject(IntPtr.Zero, null);
            EXTENDED info = new EXTENDED();
            info.Basic.LimitFlags = 0x2000; // KILL_ON_JOB_CLOSE
            if (job == IntPtr.Zero || !SetInformationJobObject(job, 9, ref info, Marshal.SizeOf(typeof(EXTENDED))))
                throw new InvalidOperationException("could not create a job object");
            log = new StreamWriter(logFile, false, new UTF8Encoding(false));
            log.AutoFlush = true;
            ProcessStartInfo si = new ProcessStartInfo(exe, arguments);
            si.UseShellExecute = false;
            si.CreateNoWindow = true;
            si.WorkingDirectory = workDir;
            si.RedirectStandardOutput = true;
            si.RedirectStandardError = true;
            si.EnvironmentVariables[envName] = envValue;
            process = new Process();
            process.StartInfo = si;
            process.OutputDataReceived += Write;
            process.ErrorDataReceived += Write;
            process.Start();
            if (!AssignProcessToJobObject(job, process.Handle))
            {
                process.Kill();
                throw new InvalidOperationException("could not put llama-swap into the job object");
            }
            process.BeginOutputReadLine();
            process.BeginErrorReadLine();
        }

        void Write(object sender, DataReceivedEventArgs e)
        {
            if (e.Data == null) return;
            lock (gate) { if (log != null) log.WriteLine(e.Data); }
        }

        public bool Running { get { return process != null && !process.HasExited; } }

        public void Kill()
        {
            if (job == IntPtr.Zero) return;
            TerminateJobObject(job, 1);
            process.WaitForExit(3000);
            CloseHandle(job);
            job = IntPtr.Zero;
            lock (gate) { log.Dispose(); log = null; }
        }
    }

    // llama-swap API. Requests run in the background; state changes arrive as events, so nothing has to be polled.
    public class SwapClient
    {
        readonly string url, key;
        volatile bool stopped;
        volatile bool connected;
        HttpWebRequest stream;
        public readonly ConcurrentQueue<string> Events = new ConcurrentQueue<string>();
        public bool Connected { get { return connected; } }

        public SwapClient(string url, string key)
        {
            this.url = url;
            this.key = key;
            Thread t = new Thread(Listen);
            t.IsBackground = true;
            t.Start();
        }

        HttpWebRequest Request(string method, string path)
        {
            HttpWebRequest r = (HttpWebRequest)WebRequest.Create(url + path);
            r.Method = method;
            r.Proxy = null;
            r.Headers["Authorization"] = "Bearer " + key;
            if (method == "POST") r.ContentLength = 0;
            return r;
        }

        void Listen()
        {
            while (!stopped)
            {
                try
                {
                    stream = Request("GET", "/api/events");
                    stream.Timeout = 3000;
                    stream.ReadWriteTimeout = Timeout.Infinite;
                    using (WebResponse resp = stream.GetResponse())
                    using (StreamReader reader = new StreamReader(resp.GetResponseStream(), Encoding.UTF8))
                    {
                        connected = true;
                        string line;
                        while (!stopped && (line = reader.ReadLine()) != null)
                            if (line.StartsWith("data:")) Events.Enqueue(line.Substring(5));
                    }
                }
                catch (Exception) { /* not up yet, or it has stopped: try again */ }
                connected = false;
                if (!stopped) Thread.Sleep(500);
            }
        }

        public Task<string> Send(string method, string path, int timeoutMs)
        {
            return Task.Run(() =>
            {
                HttpWebRequest r = Request(method, path);
                r.Timeout = timeoutMs;
                r.ReadWriteTimeout = timeoutMs;
                using (WebResponse resp = r.GetResponse())
                using (StreamReader reader = new StreamReader(resp.GetResponseStream(), Encoding.UTF8))
                    return reader.ReadToEnd();
            });
        }

        public void Stop()
        {
            stopped = true;
            HttpWebRequest s = stream;
            if (s != null) s.Abort();
        }
    }

    // Video memory through NVML: a direct call instead of starting nvidia-smi. Open only while the window needs it.
    public class VideoMemory : IDisposable
    {
        [StructLayout(LayoutKind.Sequential)] struct Memory { public ulong Total, Free, Used; }
        [DllImport("nvml.dll")] static extern int nvmlInit_v2();
        [DllImport("nvml.dll")] static extern int nvmlShutdown();
        [DllImport("nvml.dll")] static extern int nvmlDeviceGetHandleByIndex_v2(uint index, out IntPtr device);
        [DllImport("nvml.dll")] static extern int nvmlDeviceGetMemoryInfo(IntPtr device, out Memory memory);

        IntPtr device;
        bool open;

        public VideoMemory()
        {
            open = nvmlInit_v2() == 0;
            if (!open || nvmlDeviceGetHandleByIndex_v2(0, out device) != 0) { Dispose(); throw new InvalidOperationException("NVML is not available"); }
        }

        // { used, total } in GiB
        public double[] Read()
        {
            Memory m;
            if (nvmlDeviceGetMemoryInfo(device, out m) != 0) return null;
            return new double[] { m.Used / 1073741824.0, m.Total / 1073741824.0 };
        }

        public void Dispose() { if (open) { nvmlShutdown(); open = false; } }
    }
}
