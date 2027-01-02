use crate::{CuaAction, CuaDriver, CuaError, CuaResult};
use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Host-native CUA driver designed for Maya on Windows 11 (no extra Docker RAM or second LLM).
/// Runs only after `GuardedCuaExecutor` enforces `SecurityPolicy` and user approval.
#[derive(Debug, Default)]
pub struct NativeCuaDriver;

impl NativeCuaDriver {
    pub fn new() -> Self {
        Self
    }

    fn truncate_output(raw: &[u8]) -> String {
        let text = String::from_utf8_lossy(raw);
        let trimmed = text.trim();
        if trimmed.chars().count() <= 800 {
            trimmed.to_string()
        } else {
            let mut out: String = trimmed.chars().take(799).collect();
            out.push('…');
            out
        }
    }

    fn validate_app_name(name: &str) -> Result<String, CuaError> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err(CuaError::Denied("App name cannot be empty".to_string()));
        }
        // Prevent command chaining characters in app names.
        if clean
            .chars()
            .any(|c| matches!(c, '&' | '|' | ';' | '`' | '$' | '\n' | '\r' | '"'))
        {
            return Err(CuaError::Denied(format!(
                "Unsafe characters in app name: '{clean}'"
            )));
        }
        Ok(clean.to_string())
    }

    /// Maps common spoken/natural app names to fast Windows targets or URLs.
    fn resolve_app_target(raw: &str) -> String {
        let key = raw.trim().to_ascii_lowercase();
        match key.as_str() {
            "chrome" | "google chrome" => "chrome".to_string(),
            "brave" | "brave browser" => "brave".to_string(),
            "edge" | "microsoft edge" | "msedge" => "msedge".to_string(),
            "vscode" | "vs code" | "visual studio code" | "code" => "code".to_string(),
            "notepad" => "notepad".to_string(),
            "calc" | "calculator" => "calc".to_string(),
            "explorer" | "file explorer" | "files" => "explorer".to_string(),
            "settings" | "windows settings" => "ms-settings:".to_string(),
            "task manager" | "taskmgr" => "taskmgr".to_string(),
            "paint" | "mspaint" => "mspaint".to_string(),
            "terminal" | "windows terminal" => "wt".to_string(),
            "cmd" | "command prompt" => "cmd".to_string(),
            "youtube" => "https://www.youtube.com".to_string(),
            "gmail" | "mail" => "https://mail.google.com".to_string(),
            "github" => "https://github.com".to_string(),
            "whatsapp" => "whatsapp:".to_string(),
            "spotify" => "spotify:".to_string(),
            _ => raw.trim().to_string(),
        }
    }

    /// Escapes special Windows SendKeys metacharacters (`+^%~(){}[]`) for safe plain-text typing.
    #[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
    fn escape_sendkeys_text(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for ch in raw.chars() {
            match ch {
                '+' | '^' | '%' | '~' | '(' | ')' | '{' | '}' | '[' | ']' => {
                    out.push('{');
                    out.push(ch);
                    out.push('}');
                }
                '\n' => out.push_str("{ENTER}"),
                '\r' => {}
                _ => out.push(ch),
            }
        }
        out
    }

    #[cfg(target_os = "windows")]
    fn run_powershell(script: &str) -> Result<CuaResult, CuaError> {
        let output = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                script,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| CuaError::Driver(format!("Failed to run PowerShell: {e}")))?;

        let stdout = Self::truncate_output(&output.stdout);
        let stderr = Self::truncate_output(&output.stderr);
        if output.status.success() {
            Ok(CuaResult {
                success: true,
                message: if stdout.is_empty() {
                    "Action completed.".to_string()
                } else {
                    stdout
                },
            })
        } else {
            Err(CuaError::Driver(if stderr.is_empty() {
                "PowerShell action failed".to_string()
            } else {
                stderr
            }))
        }
    }
}

impl CuaDriver for NativeCuaDriver {
    fn name(&self) -> &str {
        "native-host"
    }

    fn execute(&self, action: &CuaAction) -> Result<CuaResult, CuaError> {
        match action {
            CuaAction::FocusWindow { title_contains } => {
                let target = Self::validate_app_name(title_contains)?;
                #[cfg(target_os = "windows")]
                {
                    let escaped = target.replace('\'', "''");
                    let script = format!(
                        "$p = Get-Process | Where-Object {{ $_.MainWindowTitle -like '*{escaped}*' }} | Select-Object -First 1; if (-not $p) {{ throw 'Window not found' }}; $ws = New-Object -ComObject WScript.Shell; $ws.AppActivate($p.Id) | Out-Null; $p.MainWindowTitle"
                    );
                    return Self::run_powershell(&script);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    Err(CuaError::Driver(format!(
                        "Focusing window '{target}' requires Windows host desktop"
                    )))
                }
            }
            CuaAction::InspectUiTree => {
                #[cfg(target_os = "windows")]
                {
                    let script = r#"
Add-Type -AssemblyName UIAutomationClient
$root = [System.Windows.Automation.AutomationElement]::FocusedElement
if (-not $root) { $root = [System.Windows.Automation.AutomationElement]::RootElement }
$win = $root
while ($win -and $win.Current.ControlType.ProgrammaticName -ne 'ControlType.Window' -and $win.Current.ControlType.ProgrammaticName -ne 'ControlType.Pane') {
  $parent = [System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($win)
  if (-not $parent -or $parent -eq [System.Windows.Automation.AutomationElement]::RootElement) { break }
  $win = $parent
}
$cond = [System.Windows.Automation.Condition]::TrueCondition
$items = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond) | Select-Object -First 40
$items | ForEach-Object {
  $n = $_.Current.Name
  if ($n -and $n.Trim().Length -gt 0) {
    $r = $_.Current.BoundingRectangle
    $cx = [int]($r.Left + $r.Width / 2)
    $cy = [int]($r.Top + $r.Height / 2)
    "$($_.Current.ControlType.ProgrammaticName): $n @($cx,$cy)"
  }
}
"#;
                    return Self::run_powershell(script);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    Err(CuaError::Driver(
                        "UI Automation tree inspection requires Windows host desktop".to_string(),
                    ))
                }
            }
            CuaAction::ClickElement { name } => {
                let target = Self::validate_app_name(name)?;
                #[cfg(target_os = "windows")]
                {
                    let escaped = target.replace('\'', "''");
                    let script = format!(
                        r#"
Add-Type -AssemblyName UIAutomationClient
$root = [System.Windows.Automation.AutomationElement]::FocusedElement
if (-not $root) {{ $root = [System.Windows.Automation.AutomationElement]::RootElement }}
$win = $root
while ($win -and $win.Current.ControlType.ProgrammaticName -ne 'ControlType.Window' -and $win.Current.ControlType.ProgrammaticName -ne 'ControlType.Pane') {{
  $parent = [System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($win)
  if (-not $parent -or $parent -eq [System.Windows.Automation.AutomationElement]::RootElement) {{ break }}
  $win = $parent
}}
$cond = [System.Windows.Automation.Condition]::TrueCondition
$el = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond) | Where-Object {{ $_.Current.Name -like '*{escaped}*' }} | Select-Object -First 1
if (-not $el) {{ throw 'UI element not found: {escaped}' }}
$inv = $null
if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$inv)) {{
  $inv.Invoke()
  "Invoked: $($el.Current.Name)"
}} else {{
  $r = $el.Current.BoundingRectangle
  $cx = [int]($r.Left + $r.Width / 2)
  $cy = [int]($r.Top + $r.Height / 2)
  Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public class M {{ [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y); [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e); }}'
  [M]::SetCursorPos($cx, $cy) | Out-Null
  [M]::mouse_event(0x0002,0,0,0,[UIntPtr]::Zero)
  [M]::mouse_event(0x0004,0,0,0,[UIntPtr]::Zero)
  "Clicked: $($el.Current.Name) @($cx,$cy)"
}}
"#
                    );
                    return Self::run_powershell(&script);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    Err(CuaError::Driver(format!(
                        "Clicking UI element '{target}' requires Windows host desktop"
                    )))
                }
            }
            CuaAction::OpenApp { name } => {
                let app = Self::validate_app_name(name)?;
                let target = Self::resolve_app_target(&app);
                #[cfg(target_os = "windows")]
                {
                    Command::new("cmd")
                        .args(["/C", "start", "", &target])
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn()
                        .map_err(|e| CuaError::Driver(format!("Failed to open '{target}': {e}")))?;
                    return Ok(CuaResult {
                        success: true,
                        message: format!("Opened '{target}'"),
                    });
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let status = Command::new("xdg-open")
                        .arg(&target)
                        .spawn()
                        .map_err(|e| CuaError::Driver(format!("Failed to open '{target}': {e}")))?;
                    let _ = status;
                    Ok(CuaResult {
                        success: true,
                        message: format!("Requested launch of '{target}'"),
                    })
                }
            }
            CuaAction::RunShell { command } => {
                #[cfg(target_os = "windows")]
                let output = Command::new("cmd")
                    .args(["/C", command])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .map_err(|e| CuaError::Driver(format!("Failed to run command: {e}")))?;

                #[cfg(not(target_os = "windows"))]
                let output = Command::new("sh")
                    .args(["-c", command])
                    .output()
                    .map_err(|e| CuaError::Driver(format!("Failed to run command: {e}")))?;

                let stdout = Self::truncate_output(&output.stdout);
                let stderr = Self::truncate_output(&output.stderr);
                if output.status.success() {
                    Ok(CuaResult {
                        success: true,
                        message: if stdout.is_empty() {
                            "Command succeeded.".to_string()
                        } else {
                            stdout
                        },
                    })
                } else {
                    Err(CuaError::Driver(if stderr.is_empty() {
                        format!("Command exited with {}", output.status)
                    } else {
                        stderr
                    }))
                }
            }
            CuaAction::GetScreenInfo => {
                #[cfg(target_os = "windows")]
                {
                    let script = "Add-Type -AssemblyName System.Windows.Forms; $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $p = [System.Windows.Forms.Cursor]::Position; \"screen=$($b.Width)x$($b.Height) cursor=$($p.X),$($p.Y)\"";
                    return Self::run_powershell(script);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    Err(CuaError::Driver(
                        "Screen info requires Windows host desktop".to_string(),
                    ))
                }
            }
            CuaAction::Click { x, y } => {
                #[cfg(target_os = "windows")]
                {
                    let script = format!(
                        "Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public class M {{ [DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int X, int Y); [DllImport(\"user32.dll\")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e); }}'; [M]::SetCursorPos({x}, {y}) | Out-Null; [M]::mouse_event(0x0002,0,0,0,[UIntPtr]::Zero); [M]::mouse_event(0x0004,0,0,0,[UIntPtr]::Zero);"
                    );
                    return Self::run_powershell(&script);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    Err(CuaError::Driver(format!(
                        "Mouse click ({x}, {y}) requires Windows host desktop"
                    )))
                }
            }
            CuaAction::TypeText { text } => {
                #[cfg(target_os = "windows")]
                {
                    let safe_text = Self::escape_sendkeys_text(text).replace('\'', "''");
                    let script = format!(
                        "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('{safe_text}')"
                    );
                    return Self::run_powershell(&script);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    Err(CuaError::Driver(format!(
                        "Typing '{}...' requires Windows host desktop",
                        text.chars().take(12).collect::<String>()
                    )))
                }
            }
            CuaAction::PressKey { key } => {
                #[cfg(target_os = "windows")]
                {
                    let escaped = key.replace('\'', "''");
                    let script = format!(
                        "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('{escaped}')"
                    );
                    return Self::run_powershell(&script);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    Err(CuaError::Driver(format!(
                        "Key press '{key}' requires Windows host desktop"
                    )))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_command_chaining_in_app_names() {
        assert!(NativeCuaDriver::validate_app_name("notepad").is_ok());
        assert!(NativeCuaDriver::validate_app_name("notepad && calc").is_err());
        assert!(NativeCuaDriver::validate_app_name("app; rm -rf /").is_err());
    }

    #[test]
    fn resolves_common_app_aliases() {
        assert_eq!(NativeCuaDriver::resolve_app_target("VS Code"), "code");
        assert_eq!(NativeCuaDriver::resolve_app_target("YouTube"), "https://www.youtube.com");
        assert_eq!(NativeCuaDriver::resolve_app_target("settings"), "ms-settings:");
        assert_eq!(NativeCuaDriver::resolve_app_target("brave"), "brave");
    }

    #[test]
    fn escapes_sendkeys_special_chars() {
        assert_eq!(
            NativeCuaDriver::escape_sendkeys_text("a+b^(c)\n"),
            "a{+}b{^}{(}c{)}{ENTER}"
        );
    }

    #[test]
    fn runs_safe_shell_command_when_approved() {
        let driver = NativeCuaDriver::new();
        let res = driver
            .execute(&CuaAction::RunShell {
                command: "echo maya_ok".to_string(),
            })
            .unwrap();
        assert!(res.success);
        assert!(res.message.contains("maya_ok"));
    }
}
