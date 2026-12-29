using System.ComponentModel;
using System.Diagnostics;
using System.Text;

namespace Time_Tabling;

internal static class Program
{
    private const string Usage =
        "timetabling.exe [--port 0] [--frontend <dir>] [--db <file>] [--no-browser]";

    public static async Task<int> Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        if (args is ["--help"] or ["-h"])
        {
            Console.WriteLine(Usage);
            return 0;
        }

        Options options;
        try { options = Options.Parse(args); }
        catch (ArgumentException error)
        {
            Console.Error.WriteLine($"{error.Message}\n{Usage}");
            return 2;
        }

        var executableDirectory = AppContext.BaseDirectory;
        var checkout = FindCheckout(executableDirectory);
        var stateDirectory = checkout ?? Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Timetabling");
        var logPath = Path.Combine(stateDirectory, "logs", $"timetabling-{Environment.ProcessId}.log");

        using var stop = new CancellationTokenSource();
        ConsoleCancelEventHandler cancel = (_, eventArgs) =>
        {
            eventArgs.Cancel = true;
            stop.Cancel();
        };
        Console.CancelKeyPress += cancel;

        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(logPath)!);
            using var logFile = new StreamWriter(new FileStream(
                logPath, FileMode.Append, FileAccess.Write, FileShare.Read)) { AutoFlush = true };
            var log = TextWriter.Synchronized(logFile);
            try
            {
                var frontend = Path.GetFullPath(options.Frontend ??
                    Path.Combine(checkout ?? executableDirectory, "frontend", "dist"));
                var database = Path.GetFullPath(options.Database ??
                    Path.Combine(stateDirectory, "data", "timetabling.sqlite3"));
                var backend = Path.Combine(executableDirectory, "timetabling-backend.exe");
                log.WriteLine($"Backend: {backend}\nFrontend: {frontend}\nSQLite: {database}");

                await RunServerAsync(backend, database, frontend, options, log, stop.Token);
                return 0;
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or
                ArgumentException or InvalidOperationException or Win32Exception or TimeoutException)
            {
                log.WriteLine(error);
                Console.Error.WriteLine($"{error.Message}\nLog: {logPath}");
                return 1;
            }
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested)
        {
            return 0;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine($"Cannot write log {logPath}: {error.Message}");
            return 1;
        }
        finally
        {
            Console.CancelKeyPress -= cancel;
        }
    }

    private static async Task RunServerAsync(
        string backend, string database, string frontend, Options options,
        TextWriter log, CancellationToken stop)
    {
        if (!File.Exists(backend))
            throw new FileNotFoundException($"Rust backend not found: {backend}", backend);

        var startInfo = new ProcessStartInfo(backend)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8
        };
        foreach (var argument in new[]
        {
            "serve", database, frontend, options.Port.ToString(System.Globalization.CultureInfo.InvariantCulture),
            "--parent-stdin"
        })
            startInfo.ArgumentList.Add(argument);

        using var server = new Process { StartInfo = startInfo };
        server.ErrorDataReceived += (_, eventArgs) =>
        {
            if (eventArgs.Data is string line)
                log.WriteLine($"[backend] {line}");
        };
        stop.ThrowIfCancellationRequested();
        if (!server.Start())
            throw new InvalidOperationException("The Rust backend could not be started.");

        try
        {
            server.BeginErrorReadLine();
            var ready = await server.StandardOutput.ReadLineAsync()
                .WaitAsync(TimeSpan.FromSeconds(45), stop);
            if (ready is null || !ready.StartsWith("READY ", StringComparison.Ordinal) ||
                !ushort.TryParse(ready.AsSpan(6), out var port) || port == 0)
                throw new InvalidOperationException($"Backend startup failed. SQLite: {database}");

            stop.ThrowIfCancellationRequested();
            var url = $"http://127.0.0.1:{port}/";
            log.WriteLine($"Ready: {url}");
            Console.WriteLine($"Timetabling: {url}\nSQLite: {database}\nPress Ctrl+C to stop.");
            if (!options.NoBrowser)
            {
                try { Process.Start(new ProcessStartInfo(url) { UseShellExecute = true })?.Dispose(); }
                catch (Exception error) when (error is Win32Exception or InvalidOperationException)
                {
                    log.WriteLine($"Cannot open browser: {error.Message}");
                    Console.Error.WriteLine($"Open in a browser: {url}");
                }
            }

            await server.WaitForExitAsync(stop);
            throw new InvalidOperationException($"The Rust backend exited unexpectedly (code {server.ExitCode}).");
        }
        finally
        {
            try { server.StandardInput.Close(); }
            catch (IOException) { }

            try { await server.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(8)); }
            catch (TimeoutException)
            {
                log.WriteLine("Backend stop timed out. Terminating the child process.");
                try { server.Kill(entireProcessTree: true); }
                catch (InvalidOperationException) when (server.HasExited) { }
                await server.WaitForExitAsync();
            }
        }
    }

    private static string? FindCheckout(string executableDirectory)
    {
        for (var directory = new DirectoryInfo(executableDirectory); directory is not null;
             directory = directory.Parent)
        {
            if (File.Exists(Path.Combine(directory.FullName, "backend", "Cargo.toml")) &&
                Directory.Exists(Path.Combine(directory.FullName, "frontend")))
                return directory.FullName;
        }
        return null;
    }

    private sealed record Options(int Port, string? Frontend, string? Database, bool NoBrowser)
    {
        public static Options Parse(string[] args)
        {
            int? port = null;
            string? frontend = null;
            string? database = null;
            var noBrowser = false;

            for (var i = 0; i < args.Length; i++)
            {
                var option = args[i];
                string ReadValue() =>
                    ++i < args.Length && args[i].Length > 0
                        ? args[i]
                        : throw new ArgumentException($"Missing value for {option}.");

                switch (option.ToLowerInvariant())
                {
                    case "--port" or "--backend-port" or "--frontend-port":
                        if (!ushort.TryParse(ReadValue(), out var parsed))
                            throw new ArgumentException("Port must be 0..65535.");
                        if (port.HasValue && port.Value != parsed)
                            throw new ArgumentException("Timetabling uses one shared frontend and API port.");
                        port = parsed;
                        break;
                    case "--frontend":
                        frontend = ReadValue();
                        break;
                    case "--db":
                        database = ReadValue();
                        break;
                    case "--no-browser":
                        noBrowser = true;
                        break;
                    default:
                        throw new ArgumentException($"Unknown option: {option}.");
                }
            }

            return new Options(port ?? 0, frontend, database, noBrowser);
        }
    }
}
