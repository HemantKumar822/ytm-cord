//! Windows login auto-start management via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

use std::path::Path;

pub const REGISTRY_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const VALUE_NAME: &str = "ytm-cord";

/// Format the registry command value `"<exe_path>" --background`.
pub fn format_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\" --background", exe_path.display())
}

/// Build arguments for `reg.exe add` to enable auto-start.
pub fn reg_add_args(exe_path: &Path) -> Vec<String> {
    vec![
        "add".to_owned(),
        REGISTRY_KEY.to_owned(),
        "/v".to_owned(),
        VALUE_NAME.to_owned(),
        "/t".to_owned(),
        "REG_SZ".to_owned(),
        "/d".to_owned(),
        format_autostart_command(exe_path),
        "/f".to_owned(),
    ]
}

/// Build arguments for `reg.exe delete` to disable auto-start.
pub fn reg_delete_args() -> Vec<String> {
    vec![
        "delete".to_owned(),
        REGISTRY_KEY.to_owned(),
        "/v".to_owned(),
        VALUE_NAME.to_owned(),
        "/f".to_owned(),
    ]
}

/// Build arguments for `reg.exe query` to check auto-start state.
pub fn reg_query_args() -> Vec<String> {
    vec![
        "query".to_owned(),
        REGISTRY_KEY.to_owned(),
        "/v".to_owned(),
        VALUE_NAME.to_owned(),
    ]
}

/// Parse `reg.exe query` stdout to determine whether the `ytm-cord` Run entry exists.
pub fn parse_reg_query_enabled(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let mut parts = line.split_whitespace();
        matches!(parts.next(), Some(name) if name.eq_ignore_ascii_case(VALUE_NAME))
            && matches!(parts.next(), Some(kind) if kind.eq_ignore_ascii_case("REG_SZ"))
    })
}

/// Enable silent background auto-start on login.
pub fn enable() -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        let exe_path = std::env::current_exe()
            .map_err(|err| anyhow::anyhow!("failed to resolve current executable path: {err}"))?;
        let args = reg_add_args(&exe_path);
        let output = run_reg(&args)?;
        anyhow::ensure!(
            output.status.success(),
            "reg.exe add failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }

    #[cfg(not(windows))]
    {
        anyhow::bail!(
            "Auto-start via Windows Registry is only supported on Windows; on Linux use a systemd --user service, or on macOS use a launchd LaunchAgent"
        )
    }
}

/// Disable silent background auto-start on login.
pub fn disable() -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        if !is_enabled()? {
            return Ok(());
        }
        let args = reg_delete_args();
        let output = run_reg(&args)?;
        anyhow::ensure!(
            output.status.success(),
            "reg.exe delete failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }

    #[cfg(not(windows))]
    {
        anyhow::bail!(
            "Auto-start via Windows Registry is only supported on Windows; manage your systemd --user or launchd service directly"
        )
    }
}

/// Return `true` if auto-start is currently enabled.
pub fn is_enabled() -> anyhow::Result<bool> {
    #[cfg(windows)]
    {
        let args = reg_query_args();
        let output = run_reg(&args)?;
        if !output.status.success() {
            return Ok(false);
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(parse_reg_query_enabled(&stdout))
    }

    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

/// Detach from the console window when running with `--background` on Windows.
pub fn hide_console_for_background() {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn FreeConsole() -> i32;
        }
        // SAFETY: FreeConsole takes no arguments and safely detaches the process from its console.
        unsafe {
            let _ = FreeConsole();
        }
    }
}

#[cfg(windows)]
fn run_reg(args: &[String]) -> anyhow::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    std::process::Command::new("reg.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| anyhow::anyhow!("failed to invoke reg.exe: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_quoted_autostart_command_with_background_flag() {
        let exe = Path::new(r"C:\Program Files\ytm-cord\ytm-cord.exe");
        assert_eq!(
            format_autostart_command(exe),
            r#""C:\Program Files\ytm-cord\ytm-cord.exe" --background"#
        );
    }

    #[test]
    fn builds_expected_reg_cli_arguments() {
        let exe = Path::new(r"D:\Tools\ytm-cord.exe");
        assert_eq!(
            reg_add_args(exe),
            vec![
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "ytm-cord",
                "/t",
                "REG_SZ",
                "/d",
                r#""D:\Tools\ytm-cord.exe" --background"#,
                "/f",
            ]
        );
        assert_eq!(
            reg_delete_args(),
            vec![
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "ytm-cord",
                "/f",
            ]
        );
        assert_eq!(
            reg_query_args(),
            vec![
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "ytm-cord",
            ]
        );
    }

    #[test]
    fn parses_reg_query_stdout_for_ytm_cord_entry() {
        let present = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    ytm-cord    REG_SZ    \"D:\\Tools\\ytm-cord.exe\" --background\r\n\r\n";
        assert!(parse_reg_query_enabled(present));

        let absent =
            "ERROR: The system was unable to find the specified registry key or value.\r\n";
        assert!(!parse_reg_query_enabled(absent));
    }
}
