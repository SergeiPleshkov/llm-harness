// Stands in for llama-swap in manager-e2e.ps1: same routes and events, no models. Writes every state change to calls.log.
using System;
using System.IO;
using System.Net;
using System.Text;
using System.Threading;

static class StubSwap
{
    static readonly object gate = new object();
    static Stream events;
    static bool paused;

    static void Send(string type, string data)
    {
        byte[] b = Encoding.UTF8.GetBytes("event:message\ndata:{\"type\":\"" + type + "\",\"data\":\"" + data.Replace("\"", "\\\"") + "\"}\n\n");
        lock (gate) { if (events != null) { events.Write(b, 0, b.Length); events.Flush(); } }
    }

    static void Main(string[] args)
    {
        string listen = args[Array.IndexOf(args, "-listen") + 1];
        string log = Path.Combine(Path.GetDirectoryName(args[Array.IndexOf(args, "-config") + 1]), "calls.log");
        File.AppendAllText(log, "start\n");
        HttpListener server = new HttpListener();
        server.Prefixes.Add("http://" + listen + "/");
        server.Start();
        while (true)
        {
            HttpListenerContext c = server.GetContext();
            ThreadPool.QueueUserWorkItem(delegate { Handle(c, log); });
        }
    }

    static void Handle(HttpListenerContext c, string log)
    {
        string path = c.Request.Url.AbsolutePath;
        if (c.Request.Headers["Authorization"] != "Bearer " + Environment.GetEnvironmentVariable("LLM_API_KEY")) { c.Response.StatusCode = 401; c.Response.Close(); return; }
        if (path == "/api/events")
        {
            c.Response.ContentType = "text/event-stream";
            c.Response.SendChunked = true;
            lock (gate) events = c.Response.OutputStream;
            Send("modelStatus", "[{\"id\":\"heavy\",\"state\":\"ready\",\"aliases\":[\"test-model\"]}]");
            Send("pauseChanged", "{\"paused\":" + (paused ? "true" : "false") + ",\"models\":{}}");
            return;
        }
        // The tools of the chat: one search.
        if (path == "/upstream/heavy/tools")
        {
            string search = "{\"type\":\"mcp\",\"definition\":{\"type\":\"function\",\"function\":{\"name\":\"web_search\"}}}";
            bool use = c.Request.HttpMethod == "POST";
            if (use) lock (gate) File.AppendAllText(log, "search\n");
            byte[] reply = Encoding.UTF8.GetBytes(use ? "{\"plain_text_response\":\"stub page\"}" : "[" + search + "]");
            c.Response.OutputStream.Write(reply, 0, reply.Length);
            c.Response.Close();
            return;
        }
        if (path == "/v1/models")
        {
            byte[] models = Encoding.UTF8.GetBytes("{\"data\":[{\"id\":\"heavy\"},{\"id\":\"media\"}]}");
            c.Response.OutputStream.Write(models, 0, models.Length);
            c.Response.Close();
            return;
        }
        if (path == "/upstream/media/generate")
        {
            bool music = new StreamReader(c.Request.InputStream, Encoding.UTF8).ReadToEnd().Contains("\"music\"");
            lock (gate) File.AppendAllText(log, music ? "music\n" : "video\n");
            byte[] made = Encoding.UTF8.GetBytes("{\"status\":\"accepted\"}\n{\"length\":151.2,\"files\":[{\"name\":\"" + (music ? "music_1.mp3" : "video_1.mp4") + "\",\"data\":\"ZmlsbQ==\"}]}\n");
            c.Response.OutputStream.Write(made, 0, made.Length);
            c.Response.Close();
            return;
        }
        if (path == "/v1/chat/completions")
        {
            string question = new StreamReader(c.Request.InputStream, Encoding.UTF8).ReadToEnd();
            lock (gate) File.AppendAllText(log, question.Contains("data:image/png;base64,") ? "picture\n" : "chat\n");
            if (paused) { c.Response.StatusCode = 503; c.Response.Close(); return; }
            string text = question.Contains("\u0432\u0442\u043e\u0440\u043e\u0439") ? "second answer" : "**first** answer\\n```\\nlet a = 1;\\n```";
            string delta = "{\"content\":\"" + text + "\"}";
            if (question.Contains("\u043f\u043e\u0438\u0449\u0438") && question.Contains("web_search"))   // a question that needs a search
            {
                delta = question.Contains("stub page") ? "{\"content\":\"found it\"}"
                    : "{\"tool_calls\":[{\"index\":0,\"id\":\"c0\",\"function\":{\"name\":\"web_search\",\"arguments\":\"{}\"}}]}";
            }
            if (question.Contains("\u0441\u043d\u0438\u043c\u0438"))   // a question that asks for a video
                delta = "{\"tool_calls\":[{\"index\":0,\"id\":\"c0\",\"function\":{\"name\":\"make_video\",\"arguments\":\"{\\\"prompt\\\":\\\"a cat\\\"}\"}}]}";
            if (question.Contains("\u0441\u043f\u043e\u0439"))   // a question that asks for a song
                delta = "{\"tool_calls\":[{\"index\":0,\"id\":\"c0\",\"function\":{\"name\":\"make_music\",\"arguments\":\"{\\\"style\\\":\\\"rock\\\",\\\"lyrics\\\":\\\"la\\\"}\"}}]}";
            byte[] answer = Encoding.UTF8.GetBytes("data: {\"choices\":[{\"delta\":" + delta + "}]}\n\ndata: [DONE]\n\n");
            c.Response.OutputStream.Write(answer, 0, answer.Length);
            c.Response.Close();
            return;
        }
        if (path == "/api/models/pause" || path == "/api/models/resume")
        {
            paused = path.EndsWith("pause");
            lock (gate) File.AppendAllText(log, (paused ? "pause" : "resume") + "\n");
        }
        byte[] b = Encoding.UTF8.GetBytes("{\"paused\":" + (paused ? "true" : "false") + "}");
        c.Response.OutputStream.Write(b, 0, b.Length);
        c.Response.Close();
    }
}
