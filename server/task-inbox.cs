// The task list's little HTTP server. Compiled by Add-Type with the C# 5 compiler of .NET Framework: no newer syntax.
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace LlmManager
{
    // Receives what qexec says about its tasks, on this PC or on the laptop: POST with the API key and a small JSON body.
    // Only collects the bodies; LLM Manager reads them. Listens on 127.0.0.1, "tailscale serve" passes the laptop's posts.
    public class TaskInbox
    {
        const int MaxHead = 8192, MaxBody = 4096, MaxWaiting = 200, TimeoutMs = 3000;
        readonly TcpListener listener;
        readonly string authorization;
        readonly SemaphoreSlim slots = new SemaphoreSlim(8);
        volatile bool stopped;
        public readonly ConcurrentQueue<string> Posts = new ConcurrentQueue<string>();

        public TaskInbox(int port, string key)
        {
            authorization = "Bearer " + key;
            listener = new TcpListener(IPAddress.Loopback, port);
            listener.Start(16);
            Thread t = new Thread(Listen);
            t.IsBackground = true;
            t.Start();
        }

        void Listen()
        {
            while (!stopped)
            {
                try
                {
                    TcpClient c = listener.AcceptTcpClient();
                    if (!slots.Wait(0)) { c.Close(); continue; }
                    Task.Run(() => { try { Serve(c); } catch (Exception) { /* broken request */ } finally { c.Close(); slots.Release(); } });
                }
                catch (Exception) { if (!stopped) Thread.Sleep(500); }
            }
        }

        void Serve(TcpClient c)
        {
            NetworkStream s = c.GetStream();
            // One limit for the whole request: a client that sends a byte at a time must not hold the slot.
            using (new Timer(delegate { c.Close(); }, null, TimeoutMs, Timeout.Infinite))
            {
                MemoryStream head = new MemoryStream();
                int state = 0;
                while (state < 4)
                {
                    int b = s.ReadByte();
                    if (b < 0 || head.Length >= MaxHead) return;
                    head.WriteByte((byte)b);
                    state = b == (state % 2 == 0 ? '\r' : '\n') ? state + 1 : (b == '\r' ? 1 : 0);
                }
                string[] lines = Encoding.ASCII.GetString(head.ToArray()).Split(new[] { "\r\n" }, StringSplitOptions.None);
                int length = -1;
                bool allowed = false;
                foreach (string line in lines)
                {
                    int colon = line.IndexOf(':');
                    if (colon < 0) continue;
                    string name = line.Substring(0, colon).Trim().ToLowerInvariant(), value = line.Substring(colon + 1).Trim();
                    if (name == "authorization") allowed = Same(value, authorization);
                    if (name == "content-length" && !int.TryParse(value, out length)) length = -1;
                }
                if (!allowed) { Answer(s, "401 Unauthorized"); return; }
                if (!lines[0].StartsWith("POST /tasks ") || length < 1 || length > MaxBody) { Answer(s, "400 Bad Request"); return; }
                byte[] body = new byte[length];
                for (int read = 0; read < length;)
                {
                    int n = s.Read(body, read, length - read);
                    if (n <= 0) return;
                    read += n;
                }
                if (Posts.Count < MaxWaiting) Posts.Enqueue(Encoding.UTF8.GetString(body));
                Answer(s, "204 No Content");
            }
        }

        static bool Same(string a, string b)
        {
            int diff = a.Length ^ b.Length;
            for (int i = 0; i < a.Length && i < b.Length; i++) diff |= a[i] ^ b[i];
            return diff == 0;
        }

        static void Answer(NetworkStream s, string status)
        {
            byte[] b = Encoding.ASCII.GetBytes("HTTP/1.1 " + status + "\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            s.Write(b, 0, b.Length);
        }

        public void Stop() { stopped = true; listener.Stop(); }
    }
}
