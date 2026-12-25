//! A shell's environment.

use std::collections::BTreeMap;

use dnnm_infrastructure::machine_path::SystemFolders;

/// Every variable starting so: .NET's runtime, host and SDK settings (startup hooks, profilers, diagnostic ports,
/// EventPipe output files, another runtime), NuGet's (package folders, plugins), docker's and sqlcmd's.
const DROPPED_PREFIXES: [&str; 7] = ["DOTNET_", "COMPlus_", "COR_", "CORECLR_", "NUGET_", "DOCKER_", "SQLCMD"];

pub fn join(folder: &str, name: &str) -> String {
    format!("{}\\{}", folder.trim_end_matches('\\'), name)
}

/// The shell's environment block: name=value strings, sorted (case-insensitively, as Windows wants them), each ended
/// by a NUL, and one more NUL at the end. For an Administrator shell (`harden` with Windows' folders, only when DNN
/// Manager is elevated) without the variables that make a program load other code, and PowerShell kept to the modules
/// of Windows and Program Files; and cmd doesn't run a program from the current folder - a site folder an app pool
/// can write to - before PATH.
pub fn environment_block(
    variables: impl IntoIterator<Item = (String, String)>,
    harden: Option<&SystemFolders>,
) -> String {
    let mut sorted: BTreeMap<String, (String, String)> = BTreeMap::new();
    let set = |sorted: &mut BTreeMap<String, (String, String)>, name: &str, value: String| {
        sorted.insert(name.to_uppercase(), (name.to_string(), value));
    };
    for (name, value) in variables {
        set(&mut sorted, &name, value);
    }
    if let Some(folders) = harden {
        sorted.retain(|key, _| !DROPPED_PREFIXES.iter().any(|prefix| key.starts_with(&prefix.to_uppercase())));
        for (name, folder) in folders.variables() {
            set(&mut sorted, name, folder);
        }
        let modules = format!(
            "{};{}",
            join(&folders.system, "WindowsPowerShell\\v1.0\\Modules"),
            join(&folders.program_files, "WindowsPowerShell\\Modules")
        );
        set(&mut sorted, "PSModulePath", modules);
    }
    set(&mut sorted, "NoDefaultCurrentDirectoryInExePath", "1".into());
    let mut block = String::new();
    for (name, value) in sorted.values() {
        if !name.is_empty() && !name.contains('=') && !name.contains('\0') && !value.contains('\0') {
            block.push_str(name);
            block.push('=');
            block.push_str(value);
            block.push('\0');
        }
    }
    block.push('\0');
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders() -> SystemFolders {
        SystemFolders {
            windows: "C:\\Windows".into(),
            system: "C:\\Windows\\system32".into(),
            program_files: "C:\\Program Files".into(),
            program_files_x86: "C:\\Program Files (x86)".into(),
            common_program_files: "C:\\Program Files\\Common Files".into(),
            common_program_files_x86: "C:\\Program Files (x86)\\Common Files".into(),
            program_data: "C:\\ProgramData".into(),
        }
    }

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn block_is_sorted_nul_separated_and_adds_no_current_directory() {
        let block = environment_block(vars(&[("zeta", "1"), ("Alpha", "2"), ("PATH", "C:\\x")]), None);
        assert_eq!(block, "Alpha=2\0NoDefaultCurrentDirectoryInExePath=1\0PATH=C:\\x\0zeta=1\0\0");
    }

    #[test]
    fn unelevated_shell_keeps_the_users_variables() {
        let block = environment_block(vars(&[("DOTNET_STARTUP_HOOKS", "x.dll"), ("PSModulePath", "D:\\mine")]), None);
        assert!(block.contains("DOTNET_STARTUP_HOOKS=x.dll\0"));
        assert!(block.contains("PSModulePath=D:\\mine\0"));
    }

    #[test]
    fn administrator_shell_drops_code_loading_variables_and_takes_windows_folders() {
        let block = environment_block(
            vars(&[
                ("dotnet_startup_hooks", "x.dll"),
                ("COR_PROFILER", "{x}"),
                ("DOCKER_HOST", "tcp://x"),
                ("SQLCMDPASSWORD", "x"),
                ("SystemRoot", "D:\\Evil"),
                ("PSModulePath", "D:\\mine"),
                ("Path", "C:\\Users\\me\\bin"),
            ]),
            Some(&folders()),
        );
        for gone in ["dotnet_", "COR_", "DOCKER_", "SQLCMD", "D:\\"] {
            assert!(!block.contains(gone), "{gone} in {block}");
        }
        assert!(block.contains("SystemRoot=C:\\Windows\0"));
        assert!(block.contains("ComSpec=C:\\Windows\\system32\\cmd.exe\0"));
        assert!(block.contains("SystemDrive=C:\0"));
        assert!(block.contains(
            "PSModulePath=C:\\Windows\\system32\\WindowsPowerShell\\v1.0\\Modules;C:\\Program Files\\WindowsPowerShell\\Modules\0"
        ));
        // The user's PATH stays: they type the commands.
        assert!(block.contains("Path=C:\\Users\\me\\bin\0"));
    }
}
