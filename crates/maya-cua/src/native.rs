use crate::{CuaAction, CuaDriver, CuaError, CuaResult};
use std::process::Command;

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
        if clean.chars().any(|c| matches!(c, '&' | '|' | ';' | '`' | '$' | '\n' | '\r')) {
            return Err(CuaError::Denied(format!(
                "Unsafe characters in app name: '{clean}'"
            )));
        }
        Ok(clean.to_string())
    }

    #[cfg(target_os = "windows")]
    fn run_powershell(script: &str) -> Result<CuaResult, CuaError> {
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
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
$items | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName): $($_.Current.Name)" } | Where-Object { $_ -notmatch ':\s*$' }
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
            CuaAction::OpenApp { name } => {
                let app = Self::validate_app_name(name)?;
                #[cfg(target_os = "windows")]
                {
                    let escaped = app.replace('\'', "''");
                    return Self::run_powershell(&format!("Start-Process -FilePath '{escaped}'"));
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let status = Command::new("xdg-open")
                        .arg(&app)
                        .spawn()
                        .map_err(|e| CuaError::Driver(format!("Failed to open '{app}': {e}")))?;
                    let _ = status;
                    Ok(CuaResult {
                        success: true,
                        message: format!("Requested launch of '{app}'"),
                    })
                }
            }
            CuaAction::RunShell { command } => {
                #[cfg(target_os = "windows")]
                let output = Command::new("cmd")
                    .args(["/C", command])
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
                    let escaped = text.replace('\'', "''");
                    let script = format!(
                        "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('{escaped}')"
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
