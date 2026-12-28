using System;
using System.IO;

// Compiled launcher used by clients that run MCP on a private Win32 desktop.
// Keeping desktop creation outside PowerShell avoids a loader failure when
// user32-linked children start on the fresh desktop.
internal static class TestDesktopHost
{
    private static int Main(string[] args)
    {
        if (args.Length < 2)
        {
            Console.Error.WriteLine("Usage: DeskTwillTestHost.exe <script> <switches>");
            return 2;
        }

        string script = Path.GetFullPath(args[0]);
        string root = Path.GetDirectoryName(Path.GetDirectoryName(script));
        string temp = Path.Combine(root, ".local", "mcp-dsh-temp", Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(temp);
        Environment.SetEnvironmentVariable("TEMP", temp);
        Environment.SetEnvironmentVariable("TMP", temp);

        try
        {
            string shell = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.System),
                @"WindowsPowerShell\v1.0\powershell.exe");
            DeskTwillTestDesktop.Run(shell, script, args[1]);
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
            return 1;
        }
        finally
        {
            try { Directory.Delete(temp, true); } catch { }
        }
    }
}
