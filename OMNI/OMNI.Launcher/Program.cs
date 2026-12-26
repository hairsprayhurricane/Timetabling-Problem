using System.Diagnostics;
using System.Net;
using System.Text;

const int port = 48127;
var webRoot = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "frontend"));

if (!Directory.Exists(webRoot))
{
    Console.Error.WriteLine($"Frontend directory not found: {webRoot}");
    return 1;
}

// Future integration point: start the Rust backend process here before serving the UI.
// The backend can use the same local port range and expose /api endpoints.
using var listener = new HttpListener();
listener.Prefixes.Add($"http://127.0.0.1:{port}/");
listener.Start();

var url = $"http://127.0.0.1:{port}/";
Process.Start(new ProcessStartInfo { FileName = url, UseShellExecute = true });
Console.WriteLine($"OMNI frontend is running at {url}");
Console.WriteLine("Press Ctrl+C to stop.");

Console.CancelKeyPress += (_, e) =>
{
    e.Cancel = true;
    listener.Stop();
};

try
{
    while (listener.IsListening)
    {
        var context = await listener.GetContextAsync();
        _ = Task.Run(() => ServeAsync(context, webRoot));
    }
}
catch (HttpListenerException)
{
    // Expected when the listener is stopped.
}

return 0;

static async Task ServeAsync(HttpListenerContext context, string webRoot)
{
    var relative = Uri.UnescapeDataString(context.Request.Url?.AbsolutePath.TrimStart('/') ?? "");
    if (string.IsNullOrWhiteSpace(relative)) relative = "index.html";
    relative = relative.Replace('/', Path.DirectorySeparatorChar);

    var root = Path.GetFullPath(webRoot) + Path.DirectorySeparatorChar;
    var file = Path.GetFullPath(Path.Combine(webRoot, relative));
    if (!file.StartsWith(root, StringComparison.OrdinalIgnoreCase) || !File.Exists(file))
    {
        file = Path.Combine(webRoot, "404.html");
        context.Response.StatusCode = 404;
    }

    var bytes = await File.ReadAllBytesAsync(file);
    context.Response.ContentType = ContentType(Path.GetExtension(file));
    context.Response.ContentLength64 = bytes.Length;
    await context.Response.OutputStream.WriteAsync(bytes);
    context.Response.Close();
}

static string ContentType(string extension) => extension.ToLowerInvariant() switch
{
    ".html" => "text/html; charset=utf-8",
    ".css" => "text/css; charset=utf-8",
    ".js" => "text/javascript; charset=utf-8",
    ".json" => "application/json; charset=utf-8",
    ".svg" => "image/svg+xml",
    ".png" => "image/png",
    ".jpg" or ".jpeg" => "image/jpeg",
    _ => "application/octet-stream"
};
