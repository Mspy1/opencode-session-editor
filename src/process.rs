use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn running_opencode() -> Option<PathBuf> {
    let query = r#"Get-CimInstance Win32_Process -Filter "Name LIKE 'opencode%'" | ForEach-Object { "$($_.Name)|$($_.ExecutablePath)" }"#;
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", query])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let Some((name, path)) = line.trim().split_once('|') else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        if name != "opencode.exe" && name != "opencode-desktop.exe" {
            continue;
        }
        let path = PathBuf::from(path.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

pub fn find_opencode_exe() -> Option<PathBuf> {
    if let Some(path) = running_opencode() {
        return Some(path);
    }
    let mut roots = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        if let Ok(raw) = std::fs::read_to_string(
            local.join("Programs").join("ai.opencode.desktop").join("install.json"),
        ) && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(root) = value["root"].as_str()
        {
            roots.push(PathBuf::from(root));
        }
        roots.push(local.join("Programs").join("ai.opencode.desktop"));
        roots.push(local.join("Programs").join("OpenCode"));
        roots.push(local.join("Programs").join("opencode"));
    }
    if let Ok(program_files) = std::env::var("PROGRAMFILES") {
        let program_files = PathBuf::from(program_files);
        roots.push(program_files.join("OpenCode"));
        roots.push(program_files.join("opencode"));
    }
    for root in roots {
        for name in ["opencode-desktop.exe", "OpenCode.exe", "opencode.exe"] {
            let path = root.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub fn restart_script(exe: &Path) -> String {
    let escaped = exe.display().to_string().replace('\'', "''");
    [
        "$ErrorActionPreference = 'SilentlyContinue'",
        "Start-Sleep -Milliseconds 800",
        "$names = @('OpenCode', 'opencode-desktop', 'opencode')",
        "Get-Process -Name $names | ForEach-Object { $_.CloseMainWindow() | Out-Null }",
        "$deadline = (Get-Date).AddSeconds(4)",
        "while ((Get-Date) -lt $deadline -and (Get-Process -Name $names)) { Start-Sleep -Milliseconds 250 }",
        "Get-Process -Name $names | Stop-Process -Force",
        "Get-Process -Name 'opencode-cli' | Stop-Process -Force",
        "Start-Sleep -Milliseconds 500",
        &format!("Start-Process -FilePath '{escaped}'"),
    ]
    .join("; ")
}

pub fn restart_opencode() -> Result<(), String> {
    let exe = find_opencode_exe()
        .ok_or("Could not find the OpenCode desktop executable. Restart it manually.")?;
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &restart_script(&exe),
        ])
        .creation_flags(0x0800_0208)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not restart OpenCode: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_script_quotes_the_executable_path() {
        let script = restart_script(Path::new(r"C:\Program Files\O'Reilly\opencode.exe"));
        assert!(script.contains(r"Start-Process -FilePath 'C:\Program Files\O''Reilly\opencode.exe'"));
        assert!(script.contains("Stop-Process -Force"));
        assert!(script.contains("opencode-cli"));
    }

    #[test]
    #[ignore]
    fn live_opencode_restart_target_is_valid() {
        let exe = find_opencode_exe().expect("OpenCode executable not found");
        assert!(exe.is_file(), "not a file: {}", exe.display());
        println!("OpenCode executable: {}", exe.display());
    }
}
