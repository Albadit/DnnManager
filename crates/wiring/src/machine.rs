//! Windows, IIS and the .NET Framework of this PC, for Settings → About: read from the registry with `reg.exe query`
//! (a System32 program, an argument list, a time limit). Blocks: call it off the UI thread.

use std::collections::BTreeMap;
use std::time::Duration;

use dnnm_infrastructure::process;

pub use dnnm_infrastructure::windows_security::is_elevated;

/// What the registry says about this PC (`MachineInfo`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachineFacts {
    /// "Windows 11 Pro 24H2 (build 26100.4061)".
    pub windows: String,
    /// "IIS 10.0"; None when IIS isn't installed.
    pub iis: Option<String>,
    /// "4.8.1 (release 533320)"; None when not found.
    pub net_framework: Option<String>,
}

/// The values of a `reg query` key: name → data, a `REG_DWORD` as its decimal number.
fn parse_reg_values(stdout: &str) -> BTreeMap<String, String> {
    stdout
        .lines()
        .filter(|l| l.starts_with("    "))
        .filter_map(|line| {
            let mut parts = line.trim_start().splitn(3, "    ");
            let name = parts.next()?.trim().to_string();
            let kind = parts.next()?.trim();
            let data = parts.next().unwrap_or_default().trim();
            let data = match kind {
                "REG_DWORD" | "REG_QWORD" => {
                    u64::from_str_radix(data.trim_start_matches("0x"), 16).map(|n| n.to_string()).ok()?
                }
                _ => data.to_string(),
            };
            Some((name, data))
        })
        .collect()
}

fn reg_query(key: &str) -> BTreeMap<String, String> {
    match process::run(process::system32("reg.exe"), &["query", key], Duration::from_secs(10)) {
        Ok(output) if output.success() => parse_reg_values(&output.stdout),
        _ => BTreeMap::new(),
    }
}

/// `MachineInfo.Windows` from the values of `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`.
fn windows_text(values: &BTreeMap<String, String>) -> String {
    let mut product = values.get("ProductName").cloned().unwrap_or_else(|| "Windows".into());
    let build = values.get("CurrentBuild");
    // Windows 11 still says "Windows 10" in ProductName - its build number tells.
    if build.and_then(|b| b.parse::<u32>().ok()).is_some_and(|n| n >= 22000) {
        product = product.replace("Windows 10", "Windows 11");
    }
    let display = values.get("DisplayVersion").map(|d| format!(" {d}")).unwrap_or_default();
    let ubr = values.get("UBR").map(|u| format!(".{u}")).unwrap_or_default();
    let build = build.map(|b| format!(" (build {b}{ubr})")).unwrap_or_default();
    format!("{product}{display}{build}")
}

/// `MachineInfo.NetFramework` from the v4 Full key's `Release`.
fn net_framework_text(release: Option<u32>) -> Option<String> {
    let release = release?;
    let version = match release {
        r if r >= 533320 => "4.8.1",
        r if r >= 528040 => "4.8",
        r if r >= 461808 => "4.7.2",
        r if r >= 461308 => "4.7.1",
        r if r >= 460798 => "4.7",
        r if r >= 394802 => "4.6.2",
        _ => "4.6.1 or older",
    };
    Some(format!("{version} (release {release})"))
}

/// Reads Windows, IIS and the .NET Framework from the registry - a few `reg.exe` calls; not on the UI thread.
pub fn read_machine() -> MachineFacts {
    let windows = reg_query(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let iis = reg_query(r"HKLM\SOFTWARE\Microsoft\InetStp");
    let net = reg_query(r"HKLM\SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full");
    MachineFacts {
        windows: windows_text(&windows),
        iis: iis
            .get("MajorVersion")
            .map(|major| format!("IIS {major}.{}", iis.get("MinorVersion").map(String::as_str).unwrap_or("0"))),
        net_framework: net_framework_text(net.get("Release").and_then(|r| r.parse().ok())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_reg_query_output() {
        let out = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\r\n    ProductName    REG_SZ    Windows 10 Pro\r\n    CurrentBuild    REG_SZ    26100\r\n    DisplayVersion    REG_SZ    24H2\r\n    UBR    REG_DWORD    0xfdd\r\n";
        let values = parse_reg_values(out);
        assert_eq!(values["UBR"], "4061");
        assert_eq!(windows_text(&values), "Windows 11 Pro 24H2 (build 26100.4061)");
        assert_eq!(windows_text(&BTreeMap::new()), "Windows");
    }

    #[test]
    fn names_the_net_framework_by_its_release() {
        assert_eq!(net_framework_text(Some(533320)).as_deref(), Some("4.8.1 (release 533320)"));
        assert_eq!(net_framework_text(Some(528049)).as_deref(), Some("4.8 (release 528049)"));
        assert_eq!(net_framework_text(Some(1)).as_deref(), Some("4.6.1 or older (release 1)"));
        assert_eq!(net_framework_text(None), None);
    }
}
