//! Whether nobody but administrators can change a program or a folder - the one place that decides what DNN Manager,
//! running as Administrator, may start, load or keep its own files in.
//!
//! A program in a folder the signed-in user can write to could be swapped by any program they run, which would then run
//! as Administrator. Every doubt counts against it: an entry of a kind that isn't known, or an account that can't be
//! read, is taken as anyone's.

use std::path::{Path, PathBuf};

/// Whether only administrators can change something - or that couldn't be found out (a read failed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    AdminOnly,
    OthersCanChange,
    Unknown,
}

/// Why a copy of a program installed for one account isn't started.
pub const FOR_THIS_ACCOUNT_ONLY: &str = "it is installed for your account only - programs without administrator rights could change it, and DNN Manager would run it as Administrator.";

/// NT SERVICE\TrustedInstaller, owner of Windows' own files and of Program Files: the same on every Windows.
pub const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
// Who may change a program DNN Manager runs elevated: SYSTEM, Administrators, TrustedInstaller - and "the owner of what
// is created here" (CREATOR OWNER), whose rights go to the owner, which is checked on its own.
const TRUSTED_SIDS: [&str; 4] = ["S-1-5-18", "S-1-5-32-544", "S-1-3-0", TRUSTED_INSTALLER];

const WRITE_DATA: u32 = 0x2;
const APPEND_DATA: u32 = 0x4;
const WRITE_EXTENDED_ATTRIBUTES: u32 = 0x10;
const DELETE_SUBDIRECTORIES_AND_FILES: u32 = 0x40;
const WRITE_ATTRIBUTES: u32 = 0x100;
const DELETE: u32 = 0x1_0000;
const CHANGE_PERMISSIONS: u32 = 0x4_0000;
const TAKE_OWNERSHIP: u32 = 0x8_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;

// Changing a file, or putting another in its place (or a DLL beside it).
const CHANGES: u32 = WRITE_DATA
    | APPEND_DATA
    | WRITE_EXTENDED_ATTRIBUTES
    | DELETE_SUBDIRECTORIES_AND_FILES
    | WRITE_ATTRIBUTES
    | DELETE
    | CHANGE_PERMISSIONS
    | TAKE_OWNERSHIP;

/// `file`'s own path, every link resolved, when only administrators can change it - what may be started. Err: why not,
/// as the end of a sentence ([`not_started`]).
pub fn check(file: &Path) -> Result<PathBuf, &'static str> {
    let Some(final_path) = final_path(file) else { return Err("it can't be opened to check it.") };
    match admin_only(&final_path) {
        Trust::AdminOnly => Ok(final_path),
        Trust::Unknown => Err("who may change it couldn't be read - try again in a moment."),
        Trust::OthersCanChange => {
            Err("programs without administrator rights could change it, and DNN Manager would run it as Administrator.")
        }
    }
}

/// Why `copy` isn't started, and what to do about it, for the user.
pub fn not_started(copy: &str, reason: &str) -> String {
    format!(
        "DNN Manager doesn't start {copy} as Administrator: {reason} Install it for all users (in Program Files) - DNN Manager uses that copy."
    )
}

/// The path Windows opens for `file` - every link, junction and short name on the way resolved - or None when it
/// can't be opened (or is on a network share).
fn final_path(file: &Path) -> Option<PathBuf> {
    let path = std::fs::canonicalize(file).ok()?;
    let text = path.to_str()?;
    if text.starts_with(r"\\?\UNC\") {
        return None;
    }
    Some(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text)))
}

/// Whether only administrators (and Windows) can change `file`: the file itself, its folder (a file put beside it, a DLL
/// it loads), and every folder above - none a link or junction, none that others may delete, rename or take over.
/// [`Trust::Unknown`] when a read failed for a reason that may pass (a file in use).
pub fn admin_only(file: &Path) -> Trust {
    file_trust(file).unwrap_or_else(|e| trust_after(&e))
}

/// Whether only administrators can change `folder` and what is in it, and the folders above it.
pub fn folder_admin_only(folder: &Path) -> Trust {
    folder_trust(folder).unwrap_or_else(|e| trust_after(&e))
}

/// Not even an administrator may read who can change it, or it isn't there (someone could put it there): not one to
/// trust. In use, a network hiccup: unknown, not "others can change it".
fn trust_after(error: &std::io::Error) -> Trust {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound => Trust::OthersCanChange,
        _ => Trust::Unknown,
    }
}

fn file_trust(file: &Path) -> std::io::Result<Trust> {
    let meta = std::fs::symlink_metadata(file)?;
    if !meta.is_file() || is_link(&meta) || !Security::read(file)?.admin_only(CHANGES, true, false) {
        return Ok(Trust::OthersCanChange);
    }
    match file.parent() {
        Some(folder) => folder_trust(folder),
        None => Ok(Trust::OthersCanChange),
    }
}

fn folder_trust(folder: &Path) -> std::io::Result<Trust> {
    if is_link(&std::fs::symlink_metadata(folder)?) {
        return Ok(Trust::OthersCanChange);
    }
    let mut rules = Security::read(folder)?;
    if !rules.admin_only(CHANGES, true, false) {
        return Ok(Trust::OthersCanChange);
    }
    // The folders above may let others make folders (C:\ does) - not delete, rename or take over one on the way.
    let mut below = folder;
    while let Some(parent) = below.parent() {
        if parent.parent().is_some() && is_link(&std::fs::symlink_metadata(parent)?) {
            return Ok(Trust::OthersCanChange);
        }
        let parent_rules = Security::read(parent)?;
        if !rules.admin_only(DELETE | CHANGE_PERMISSIONS | TAKE_OWNERSHIP, false, true)
            || !parent_rules.admin_only(
                DELETE_SUBDIRECTORIES_AND_FILES | CHANGE_PERMISSIONS | TAKE_OWNERSHIP,
                false,
                true,
            )
        {
            return Ok(Trust::OthersCanChange);
        }
        rules = parent_rules;
        below = parent;
    }
    Ok(Trust::AdminOnly)
}

#[cfg(windows)]
fn is_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// An entry that allows something: who, what (the mask as stored), and whether it is only for what is made inside.
#[derive(Debug, Clone)]
struct Allowed {
    sid: String,
    mask: u32,
    inherit_only: bool,
}

/// The owner of a file or folder and the entries that allow something - None without a DACL: everyone may do anything.
#[derive(Debug, Clone)]
struct Security {
    owner: Option<String>,
    allowed: Option<Vec<Allowed>>,
}

impl Security {
    /// Whether only trusted accounts may do any of `rights` - and own it, with `check_owner`.
    fn admin_only(&self, rights: u32, check_owner: bool, skip_inherit_only: bool) -> bool {
        if check_owner && self.owner.as_deref().is_some_and(|owner| !TRUSTED_SIDS.contains(&owner)) {
            return false;
        }
        let Some(allowed) = &self.allowed else { return false };
        !allowed.iter().any(|entry| {
            // The generic rights to write count as every change - a little stricter than what they stand for.
            let mask = if entry.mask & (GENERIC_ALL | GENERIC_WRITE) != 0 { entry.mask | CHANGES } else { entry.mask };
            // An inherit-only entry is for what is made inside the folder, not for the folder itself.
            mask & rights != 0
                && !(skip_inherit_only && entry.inherit_only)
                && !TRUSTED_SIDS.contains(&entry.sid.as_str())
        })
    }

    #[cfg(windows)]
    fn read(path: &Path) -> std::io::Result<Security> {
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        };
        use windows::core::HSTRING;

        let mut owner = PSID::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: Windows allocates the descriptor; owner and DACL point into it, and it is freed after they are read.
        unsafe {
            let error = GetNamedSecurityInfoW(
                &HSTRING::from(path.as_os_str()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                Some(&mut dacl),
                None,
                &mut descriptor,
            );
            if error.is_err() {
                return Err(std::io::Error::from_raw_os_error(error.0 as i32));
            }
            let allowed = if dacl.is_null() { Ok(None) } else { allowed_entries(dacl).map(Some) };
            let security = allowed.map(|allowed| Security { owner: sid_string(owner), allowed });
            let _ = LocalFree(Some(HLOCAL(descriptor.0)));
            security
        }
    }

    /// Only Windows has these rules.
    #[cfg(not(windows))]
    fn read(_path: &Path) -> std::io::Result<Security> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

/// The entries of `dacl` that allow something. An entry that can't be read is an error, never skipped.
///
/// # Safety
/// `dacl` points to a valid ACL.
#[cfg(windows)]
unsafe fn allowed_entries(dacl: *const windows::Win32::Security::ACL) -> std::io::Result<Vec<Allowed>> {
    use windows::Win32::Security::{ACCESS_ALLOWED_ACE, ACE_HEADER, GetAce, INHERIT_ONLY_ACE, PSID};
    // The kinds of entry that allow something: plain, for an object, with a condition, and both.
    const ALLOWED: u8 = 0;
    const ALLOWED_OBJECT: u8 = 5;
    const ALLOWED_CALLBACK: u8 = 9;
    const ALLOWED_CALLBACK_OBJECT: u8 = 11;

    let mut entries = Vec::new();
    // SAFETY: the caller's; each entry GetAce gives starts with its header, and the kinds read further have a mask next.
    unsafe {
        for index in 0..u32::from((*dacl).AceCount) {
            let mut ace = std::ptr::null_mut();
            GetAce(dacl, index, &mut ace)?;
            let header = &*(ace as *const ACE_HEADER);
            let entry = ace as *const ACCESS_ALLOWED_ACE;
            let sid = match header.AceType {
                ALLOWED | ALLOWED_CALLBACK => {
                    sid_string(PSID(std::ptr::addr_of!((*entry).SidStart) as *mut _)).unwrap_or_default()
                }
                // Its SID is further in: it counts as anyone's.
                ALLOWED_OBJECT | ALLOWED_CALLBACK_OBJECT => String::new(),
                _ => continue,
            };
            let inherit_only = u32::from(header.AceFlags) & INHERIT_ONLY_ACE.0 != 0;
            entries.push(Allowed { sid, mask: (*entry).Mask, inherit_only });
        }
    }
    Ok(entries)
}

/// # Safety
/// `sid` is null or a valid SID.
#[cfg(windows)]
unsafe fn sid_string(sid: windows::Win32::Security::PSID) -> Option<String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::core::PWSTR;
    if sid.is_invalid() {
        return None;
    }
    let mut text = PWSTR::null();
    // SAFETY: the caller's; the string Windows allocates is freed after it is copied.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text).ok()?;
        let value = text.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM: &str = "S-1-5-18";
    const USERS: &str = "S-1-5-32-545";
    const A_USER: &str = "S-1-5-21-1-2-3-1001";

    fn security(owner: &str, entries: &[(&str, u32, bool)]) -> Security {
        let allowed = entries.iter().map(|&(sid, mask, inherit_only)| Allowed { sid: sid.into(), mask, inherit_only });
        Security { owner: Some(owner.into()), allowed: Some(allowed.collect()) }
    }

    #[test]
    fn only_the_trusted_accounts_may_change_it() {
        let readable = security(TRUSTED_INSTALLER, &[(SYSTEM, 0x1F_01FF, false), (USERS, 0x12_00A9, false)]);
        assert!(readable.admin_only(CHANGES, true, false), "others may read and run it");
        for right in [
            WRITE_DATA,
            APPEND_DATA,
            WRITE_EXTENDED_ATTRIBUTES,
            DELETE_SUBDIRECTORIES_AND_FILES,
            WRITE_ATTRIBUTES,
            DELETE,
            CHANGE_PERMISSIONS,
            TAKE_OWNERSHIP,
            GENERIC_ALL,
            GENERIC_WRITE,
        ] {
            assert!(!security(SYSTEM, &[(USERS, right, false)]).admin_only(CHANGES, true, false), "{right:#x}");
        }
        // An account that couldn't be read, or an entry for an object, is anyone's.
        assert!(!security(SYSTEM, &[("", WRITE_DATA, false)]).admin_only(CHANGES, true, false));
        assert!(!Security { owner: Some(SYSTEM.into()), allowed: None }.admin_only(CHANGES, true, false), "no DACL");
    }

    #[test]
    fn a_users_own_file_isnt_trusted_whatever_its_rules() {
        assert!(!security(A_USER, &[]).admin_only(CHANGES, true, false));
        assert!(security(A_USER, &[]).admin_only(CHANGES, false, true), "a folder above: its rules decide");
    }

    #[test]
    fn a_folder_above_may_have_rules_for_what_is_made_inside() {
        let take_over = DELETE | CHANGE_PERMISSIONS | TAKE_OWNERSHIP;
        let inside_only = security(SYSTEM, &[(USERS, GENERIC_WRITE, true)]);
        assert!(inside_only.admin_only(take_over, false, true));
        assert!(!inside_only.admin_only(CHANGES, true, false));
        let itself = security(SYSTEM, &[(USERS, GENERIC_WRITE, false)]);
        assert!(!itself.admin_only(take_over, false, true), "generic write counts as every change");
        assert!(security(SYSTEM, &[(USERS, APPEND_DATA, false)]).admin_only(take_over, false, true), "as C:\\ has it");
    }

    #[test]
    fn a_failed_read_is_never_trusted() {
        use std::io::ErrorKind;
        assert_eq!(trust_after(&ErrorKind::PermissionDenied.into()), Trust::OthersCanChange);
        assert_eq!(trust_after(&ErrorKind::NotFound.into()), Trust::OthersCanChange);
        assert_eq!(trust_after(&ErrorKind::TimedOut.into()), Trust::Unknown);
    }

    #[test]
    fn says_why_a_program_isnt_started() {
        assert_eq!(
            not_started(r"C:\Users\x\docker.exe", "it can't be opened to check it."),
            r"DNN Manager doesn't start C:\Users\x\docker.exe as Administrator: it can't be opened to check it. Install it for all users (in Program Files) - DNN Manager uses that copy."
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_own_programs_are_trusted() {
        let cmd = crate::process::system32("cmd.exe");
        assert_eq!(admin_only(&cmd), Trust::AdminOnly);
        assert_eq!(folder_admin_only(cmd.parent().unwrap()), Trust::AdminOnly);
        assert_eq!(check(&cmd).unwrap().file_name().unwrap().to_ascii_lowercase(), "cmd.exe");
        assert_ne!(admin_only(cmd.parent().unwrap()), Trust::AdminOnly, "a folder isn't a program");
    }

    #[cfg(windows)]
    #[test]
    fn what_is_in_the_users_own_folders_isnt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tool.exe");
        std::fs::write(&file, b"MZ").unwrap();
        assert_eq!(admin_only(&file), Trust::OthersCanChange);
        assert_eq!(folder_admin_only(dir.path()), Trust::OthersCanChange);
        assert!(check(&file).unwrap_err().starts_with("programs without administrator rights"));
        assert_eq!(admin_only(&dir.path().join("missing.exe")), Trust::OthersCanChange);
        assert_eq!(check(&dir.path().join("missing.exe")), Err("it can't be opened to check it."));

        // A junction to Windows' own folder: the program behind it is trusted by its own path, never by the junction's.
        let junction = dir.path().join("junction");
        let system32 = crate::process::system32("");
        let made = std::process::Command::new(crate::process::system32("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .args([&junction, &system32])
            .output()
            .unwrap();
        assert!(made.status.success());
        assert_eq!(folder_admin_only(&junction), Trust::OthersCanChange);
        assert_eq!(admin_only(&junction.join("cmd.exe")), Trust::OthersCanChange);
        assert_eq!(check(&junction.join("cmd.exe")).unwrap(), check(&system32.join("cmd.exe")).unwrap());
        std::fs::remove_dir(&junction).unwrap();
    }
}
