# DeskTwill GPUI MCP for DeepSeek Harness

This configuration-only bundle registers the project-local `gpui-mcp` server
as the `desktwill_gpui` stdio server in the DSH MCP manager. Its tools appear
under `mcp__desktwill_gpui__*`.

The server runs the compiled `DeskTwillTestHost.exe` from
`.local\mcp-dsh\`, passing `scripts/check-launch.ps1 -McpStdio` from the
DeskTwill repository root. The host uses `scripts/TestDesktop.cs` to create and
verify a fresh Win32 background desktop, then runs the MCP worker and gpui-mcp
inside it. The GPUI fixture is built and launched only on the first
`tools/call`. The release build is not used or modified.

Build or refresh the host after changing `mcp/TestDesktopHost.cs` or
`scripts/TestDesktop.cs`:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\mcp\build-dsh-host.ps1
```

The host exists because Windows can fail user32 initialization for
user32-linked children when the private desktop is created and launched from
inside the DSH PowerShell process. The compiled host keeps the same verified
private-desktop isolation while avoiding that failure.

## Usage

1. Call `list_apps` to build and open the fixture, then select its `target_id`.
2. Call `get_ui_tree` to inspect controls; `click_element`,
   `pointer_drag`, and `keyboard` drive synthetic input.
3. Use `execute_app_command` with `render_preview` to render the current GPUI
   scene to a PNG under `.local/mcp-artifacts/`.
4. Close the fixture or disable the bundle when finished. Calls can take up
   to five minutes; the first call may also build the fixture.

The host build generates the local `cordis.patch.yml` from the template
in this directory. After moving the checkout, run the build script with
`-Force` to regenerate the paths. This replaces any custom edits to that file.

See [the project MCP guide](../README.md) for the full workflow and the
isolation rules that apply to every test run.
