using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Text;

namespace Time_Tabling;

/// <summary>Local Loader: opens frontend/backend localhost ports and a browser window.</summary>
internal static class Program
{
    public static async Task Main(string[] args)
    {
        var options = Options.Parse(args);
        var root = AppContext.BaseDirectory;
        var projectRoot = FindProjectRoot(root);
        var frontendRoot = Path.GetFullPath(options.FrontendDirectory ?? Path.Combine(projectRoot, "frontend", "dist"));
        var backendDirectory = Path.Combine(projectRoot, "backend");
        var apiDirectory = Path.Combine(projectRoot, "api");
        var dataDirectory = Path.Combine(root, "data");
        var logsDirectory = Path.Combine(root, "logs");
        Directory.CreateDirectory(frontendRoot);
        Directory.CreateDirectory(backendDirectory);
        Directory.CreateDirectory(apiDirectory);
        Directory.CreateDirectory(dataDirectory);
        Directory.CreateDirectory(logsDirectory);
        var frontendPort = options.FrontendPort == 0 ? FindFreePort() : options.FrontendPort;
        var backendPort = options.BackendPort == 0 ? FindFreePort() : options.BackendPort;
        if (frontendPort == backendPort) backendPort = FindFreePort();
        var prefix = $"http://127.0.0.1:{frontendPort}/";

        using var backendStub = new TcpListener(IPAddress.Loopback, backendPort);
        try { backendStub.Start(); }
        catch (SocketException ex)
        {
            Console.Error.WriteLine($"Cannot start backend port localhost:{backendPort}: {ex.Message}");
            return;
        }

        using var listener = new TcpListener(IPAddress.Loopback, frontendPort);
        try { listener.Start(); }
        catch (SocketException ex)
        {
            Console.Error.WriteLine($"Cannot start localhost:{frontendPort}: {ex.Message}");
            backendStub.Stop();
            return;
        }

        using var stop = new CancellationTokenSource();
        _ = RunBackendStubAsync(backendStub, stop.Token);
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; stop.Cancel(); };
        AppDomain.CurrentDomain.ProcessExit += (_, _) =>
        {
            try { listener.Stop(); } catch (ObjectDisposedException) { }
            try { backendStub.Stop(); } catch (ObjectDisposedException) { }
        };
        Console.WriteLine($"Timetabling Loader listening on {prefix}");
        Console.WriteLine($"Backend port:  http://127.0.0.1:{backendPort}/");
        Console.WriteLine($"Loader:       {root}");
        Console.WriteLine($"Project:      {projectRoot}");
        Console.WriteLine($"Frontend:     {frontendRoot}");
        Console.WriteLine($"Backend:      {backendDirectory}");
        Console.WriteLine($"API:          {apiDirectory}");
        Console.WriteLine($"Data:         {dataDirectory}");
        Console.WriteLine($"Logs:         {logsDirectory}");
        Console.WriteLine("Backend port is held by the API stub; no backend process is started by Loader.");
        if (!options.NoBrowser) OpenBrowser(prefix);

        try
        {
            while (!stop.IsCancellationRequested)
            {
                var contextTask = listener.AcceptTcpClientAsync(stop.Token).AsTask();
                var completed = await Task.WhenAny(contextTask, Task.Delay(Timeout.Infinite, stop.Token));
                if (completed != contextTask) break;
                await HandleRequestAsync(await contextTask, frontendRoot);
            }
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
        finally
        {
            listener.Stop();
            backendStub.Stop();
            stop.Cancel();
        }
    }

    private static async Task RunBackendStubAsync(TcpListener listener, CancellationToken token)
    {
        try
        {
            while (!token.IsCancellationRequested)
                await HandleBackendStubRequestAsync(await listener.AcceptTcpClientAsync(token));
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        catch (SocketException) when (token.IsCancellationRequested) { }
    }

    private static async Task HandleBackendStubRequestAsync(TcpClient client)
    {
        using (client)
        using (var stream = client.GetStream())
        {
            var body = Encoding.UTF8.GetBytes("{\"status\":\"loader-stub\",\"message\":\"Backend API is not connected yet\"}");
            await WriteResponseAsync(stream, 200, "application/json; charset=utf-8", body);
        }
    }

    private static async Task HandleRequestAsync(TcpClient client, string frontendRoot)
    {
        using (client)
        using (var stream = client.GetStream())
        {
            try
            {
                var buffer = new byte[8192];
                var read = await stream.ReadAsync(buffer);
                var request = Encoding.ASCII.GetString(buffer, 0, read);
                var requestLine = request.Split("\r\n", StringSplitOptions.None).FirstOrDefault() ?? "";
                var parts = requestLine.Split(' ', StringSplitOptions.RemoveEmptyEntries);
                var requestPath = parts.Length > 1 ? new Uri("http://localhost" + parts[1]).AbsolutePath : "/";
                requestPath = Uri.UnescapeDataString(requestPath).TrimStart('/');
                if (string.IsNullOrEmpty(requestPath)) requestPath = "index.html";
                if (requestPath.Contains("..", StringComparison.Ordinal) || requestPath.Contains('\0'))
                {
                    await WriteResponseAsync(stream, 400, "text/plain; charset=utf-8", Encoding.UTF8.GetBytes("Bad request"));
                    return;
                }

                var candidate = Path.GetFullPath(Path.Combine(frontendRoot, requestPath));
                var rootWithSeparator = frontendRoot.EndsWith(Path.DirectorySeparatorChar) ? frontendRoot : frontendRoot + Path.DirectorySeparatorChar;
                if (File.Exists(candidate) && candidate.StartsWith(rootWithSeparator, StringComparison.OrdinalIgnoreCase))
                {
                    await WriteResponseAsync(stream, 200, ContentType(Path.GetExtension(candidate)), await File.ReadAllBytesAsync(candidate));
                    return;
                }

                var index = Path.Combine(frontendRoot, "index.html");
                if (File.Exists(index))
                {
                    await WriteResponseAsync(stream, 200, "text/html; charset=utf-8", await File.ReadAllBytesAsync(index));
                    return;
                }

                var html = "<!doctype html><meta charset=\"utf-8\"><title>Timetabling</title>" +
                           "<h1>Timetabling Loader is running</h1><p>Frontend build не найден. " +
                           "Положите его в <code>frontend/dist</code> рядом с exe.</p>";
                await WriteResponseAsync(stream, 200, "text/html; charset=utf-8", Encoding.UTF8.GetBytes(html));
            }
            catch (IOException) { }
        }
    }

    private static async Task WriteResponseAsync(NetworkStream stream, int status, string contentType, byte[] body)
    {
        var reason = status == 200 ? "OK" : "Bad Request";
        var header = $"HTTP/1.1 {status} {reason}\r\nContent-Type: {contentType}\r\nContent-Length: {body.Length}\r\nConnection: close\r\n\r\n";
        await stream.WriteAsync(Encoding.ASCII.GetBytes(header));
        await stream.WriteAsync(body);
    }

    private static string ContentType(string extension) => extension.ToLowerInvariant() switch
    {
        ".html" or ".htm" => "text/html; charset=utf-8", ".css" => "text/css; charset=utf-8",
        ".js" or ".mjs" => "application/javascript; charset=utf-8", ".json" => "application/json; charset=utf-8",
        ".svg" => "image/svg+xml", ".png" => "image/png", ".jpg" or ".jpeg" => "image/jpeg", ".ico" => "image/x-icon",
        _ => "application/octet-stream"
    };

    private static int FindFreePort()
    {
        using var tcp = new TcpListener(IPAddress.Loopback, 0);
        tcp.Start();
        return ((IPEndPoint)tcp.LocalEndpoint).Port;
    }

    private static string FindProjectRoot(string executableDirectory)
    {
        var current = new DirectoryInfo(executableDirectory);
        for (var level = 0; level < 8 && current is not null; level++, current = current.Parent)
            if (Directory.Exists(Path.Combine(current.FullName, "frontend")) && Directory.Exists(Path.Combine(current.FullName, "backend")) && Directory.Exists(Path.Combine(current.FullName, "api"))) return current.FullName;
        var parent = new DirectoryInfo(executableDirectory).Parent;
        if (parent is not null && Directory.Exists(Path.Combine(parent.FullName, "frontend"))) return parent.FullName;
        return executableDirectory;
    }

    private static void OpenBrowser(string url)
    {
        try { Process.Start(new ProcessStartInfo { FileName = url, UseShellExecute = true }); }
        catch (Exception ex) { Console.Error.WriteLine($"Browser could not be opened: {ex.Message}\nOpen manually: {url}"); }
    }

    private sealed record Options(int FrontendPort, int BackendPort, string? FrontendDirectory, bool NoBrowser)
    {
        public static Options Parse(string[] args)
        {
            var frontendPort = 0; var backendPort = 0; string? frontend = null; var noBrowser = false;
            for (var i = 0; i < args.Length; i++)
                switch (args[i].ToLowerInvariant())
                {
                    case "--port" or "--frontend-port" when i + 1 < args.Length && int.TryParse(args[++i], out var parsed): frontendPort = parsed; break;
                    case "--backend-port" when i + 1 < args.Length && int.TryParse(args[++i], out var parsedBackend): backendPort = parsedBackend; break;
                    case "--frontend" when i + 1 < args.Length: frontend = args[++i]; break;
                    case "--no-browser": noBrowser = true; break;
                    case "--help": Console.WriteLine("timetabling.exe [--frontend-port 0] [--backend-port 0] [--frontend <dir>] [--no-browser]"); Environment.Exit(0); break;
                    default: Console.Error.WriteLine($"Unknown option: {args[i]}"); Environment.Exit(2); break;
                }
            if (frontendPort is < 0 or > 65535 || backendPort is < 0 or > 65535) { Console.Error.WriteLine("Ports must be 0..65535."); Environment.Exit(2); }
            return new Options(frontendPort, backendPort, frontend, noBrowser);
        }
    }
}
