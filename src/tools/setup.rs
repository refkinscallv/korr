//! `korr setup`: installs this executable on the PATH and adds editor support
//! (VS Code family, Sublime Text, Vim / Neovim) from files embedded in the
//! binary, so a downloaded release needs nothing else.
//!
//! ```text
//! korr setup                      install korr + editor support
//! korr setup --prefix ~/.local    binary in ~/.local/bin
//! korr setup --no-editors         binary only
//! korr setup --editors-only       editor support only
//! korr setup --uninstall          remove both
//! ```
//!
//! A release file named `korr-setup-*` runs this automatically when started
//! without arguments (for example by double-clicking it on Windows).

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

macro_rules! embed {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!("../../editors/", $path)) as &[u8])),*]
    };
}

/// Editor files, by path below `editors/`.
const FILES: &[(&str, &[u8])] = embed![
    "vscode/package.json",
    "vscode/extension.js",
    "vscode/api.json",
    "vscode/stubs/stdlib.krr",
    "vscode/language-configuration.json",
    "vscode/snippets/korr.json",
    "vscode/syntaxes/korr.tmLanguage.json",
    "vscode/icons/korr.png",
    "vscode/icons/krr-file.svg",
    "vscode/README.md",
    "vscode/LICENSE",
    "sublime/Korr.tmLanguage",
    "sublime/Korr.sublime-completions",
    "sublime/Korr.sublime-settings",
    "sublime/Comments.tmPreferences",
    "sublime/Indentation.tmPreferences",
    "sublime/README.md",
    "vim/ftdetect/korr.vim",
    "vim/ftplugin/korr.vim",
    "vim/indent/korr.vim",
    "vim/syntax/korr.vim",
];

const EXT_ID: &str = "korr.korr-lang";

fn ext_version() -> String {
    let pkg = FILES
        .iter()
        .find(|(p, _)| *p == "vscode/package.json")
        .map(|(_, b)| String::from_utf8_lossy(b).to_string())
        .unwrap_or_default();
    pkg.lines()
        .find_map(|l| l.trim().strip_prefix("\"version\": \"").and_then(|r| r.split('"').next()).map(str::to_string))
        .unwrap_or_else(|| "0.0.0".into())
}

struct Options {
    prefix: Option<PathBuf>,
    vsix: Option<PathBuf>,
    binary: bool,
    editors: bool,
    uninstall: bool,
}

/// True when this executable is a `korr-setup-*` download started with no
/// arguments: run the installer and keep the window open at the end.
pub fn is_setup_download() -> bool {
    std::env::args().len() == 1
        && std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .is_some_and(|s| s.contains("setup") || s.contains("installer"))
}

pub fn main(args: &[String], pause: bool) -> i32 {
    let mut o = Options { prefix: None, vsix: None, binary: true, editors: true, uninstall: false };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prefix" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("error: --prefix needs a folder");
                    return 2;
                };
                o.prefix = Some(expand_home(p));
                i += 1;
            }
            "--vsix" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("error: --vsix needs a file name");
                    return 2;
                };
                o.vsix = Some(expand_home(p));
                i += 1;
            }
            "--no-editors" => o.editors = false,
            "--editors-only" => o.binary = false,
            "--uninstall" => o.uninstall = true,
            "-h" | "--help" => {
                println!(
                    "korr setup: install korr on your PATH and add editor support\n\n  \
                     korr setup                    binary + editors (VS Code, VSCodium, Cursor, Windsurf, Sublime Text, Vim, Neovim)\n  \
                     korr setup --prefix <dir>     put the binary in <dir>/bin\n  \
                     korr setup --no-editors       binary only\n  \
                     korr setup --editors-only     editor support only\n  \
                     korr setup --uninstall        remove what setup installed\n  \
                     korr setup --vsix <file>      write the VS Code extension package (install it with\n                                   \
                     code --install-extension <file>, or Extensions > ... > Install from VSIX)"
                );
                return 0;
            }
            other => {
                eprintln!("error: unknown option '{}' (see korr setup --help)", other);
                return 2;
            }
        }
        i += 1;
    }
    if let Some(path) = &o.vsix {
        return match crate::tools::vsix::build(&vscode_files())
            .and_then(|v| std::fs::write(path, v).map_err(|e| format!("cannot write {}: {}", path.display(), e)))
        {
            Ok(()) => {
                println!("wrote {}", path.display());
                println!("install it with: code --install-extension {}", path.display());
                0
            }
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        };
    }
    let code = match if o.uninstall { uninstall(&o) } else { install(&o) } {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {}", e);
            1
        }
    };
    if pause && std::io::stdin().is_terminal() {
        print!("\nPress Enter to close...");
        let _ = std::io::stdout().flush();
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    code
}

// ---------- locations ----------

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        Some(rest) => home().join(rest),
        None if p == "~" => home(),
        None => PathBuf::from(p),
    }
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

/// Folder the binary goes into.
fn bin_dir(o: &Options) -> PathBuf {
    if let Some(p) = &o.prefix {
        return if cfg!(windows) { p.clone() } else { p.join("bin") };
    }
    if cfg!(windows) {
        return env_dir("LOCALAPPDATA")
            .unwrap_or_else(|| home().join("AppData").join("Local"))
            .join("Programs")
            .join("Korr");
    }
    let system = PathBuf::from("/usr/local/bin");
    if is_writable(&system) { system } else { home().join(".local").join("bin") }
}

fn is_writable(dir: &Path) -> bool {
    let mut probe = dir.to_path_buf();
    while !probe.exists() {
        match probe.parent() {
            Some(p) => probe = p.to_path_buf(),
            None => return false,
        }
    }
    let test = probe.join(format!(".korr-write-test-{}", std::process::id()));
    match std::fs::File::create(&test) {
        Ok(_) => {
            let _ = std::fs::remove_file(&test);
            true
        }
        Err(_) => false,
    }
}

fn on_path(cmd: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else { return false };
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{cmd}.exe"), format!("{cmd}.cmd"), format!("{cmd}.bat")]
    } else {
        vec![cmd.to_string()]
    };
    std::env::split_paths(&paths).any(|d| names.iter().any(|n| d.join(n).is_file()))
}

fn find_on_path(cmd: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{cmd}.cmd"), format!("{cmd}.exe"), format!("{cmd}.bat")]
    } else {
        vec![cmd.to_string()]
    };
    std::env::split_paths(&paths).flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

/// VS Code or an editor built on it.
struct CodeEditor {
    name: &'static str,
    /// its command-line program, used to install the extension properly
    cli: Option<PathBuf>,
    /// where it keeps extensions (used when there is no command-line program)
    ext_dir: PathBuf,
}

/// Where an editor of the VS Code family is installed.
struct EditorFamily {
    name: &'static str,
    /// settings folder in the home folder (holds `extensions/`)
    settings: &'static str,
    /// command-line program
    command: &'static str,
    /// the program below `%LOCALAPPDATA%\Programs`, `%ProgramFiles%` or `%ProgramFiles(x86)%`
    windows: &'static str,
    /// the program inside `/Applications` or `~/Applications`
    macos: &'static str,
    /// usual program paths on Linux
    linux: &'static [&'static str],
}

/// The VS Code family editors on this machine. An editor counts when its
/// command-line program is on the PATH or in its usual install folder, or when
/// its settings folder exists.
fn code_editors() -> Vec<CodeEditor> {
    let h = home();
    let families = [
        EditorFamily {
            name: "VS Code",
            settings: ".vscode",
            command: "code",
            windows: r"Microsoft VS Code\bin\code.cmd",
            macos: "Visual Studio Code.app/Contents/Resources/app/bin/code",
            linux: &["/usr/bin/code", "/snap/bin/code", "/usr/share/code/bin/code"],
        },
        EditorFamily {
            name: "VS Code Insiders",
            settings: ".vscode-insiders",
            command: "code-insiders",
            windows: r"Microsoft VS Code Insiders\bin\code-insiders.cmd",
            macos: "Visual Studio Code - Insiders.app/Contents/Resources/app/bin/code",
            linux: &["/usr/bin/code-insiders", "/snap/bin/code-insiders"],
        },
        EditorFamily {
            name: "VSCodium",
            settings: ".vscode-oss",
            command: "codium",
            windows: r"VSCodium\bin\codium.cmd",
            macos: "VSCodium.app/Contents/Resources/app/bin/codium",
            linux: &["/usr/bin/codium", "/snap/bin/codium"],
        },
        EditorFamily {
            name: "Cursor",
            settings: ".cursor",
            command: "cursor",
            windows: r"cursor\resources\app\bin\cursor.cmd",
            macos: "Cursor.app/Contents/Resources/app/bin/cursor",
            linux: &["/usr/bin/cursor"],
        },
        EditorFamily {
            name: "Windsurf",
            settings: ".windsurf",
            command: "windsurf",
            windows: r"Windsurf\bin\windsurf.cmd",
            macos: "Windsurf.app/Contents/Resources/app/bin/windsurf",
            linux: &["/usr/bin/windsurf"],
        },
    ];
    let mut out = Vec::new();
    for EditorFamily { name, settings: dir, command: cmd, windows: win, macos: mac, linux } in families {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if cfg!(windows) {
            if let Some(local) = env_dir("LOCALAPPDATA") {
                candidates.push(local.join("Programs").join(win));
            }
            for var in ["ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(pf) = env_dir(var) {
                    candidates.push(pf.join(win));
                }
            }
        } else if cfg!(target_os = "macos") {
            candidates.push(PathBuf::from("/Applications").join(mac));
            candidates.push(h.join("Applications").join(mac));
        } else {
            candidates.extend(linux.iter().map(PathBuf::from));
        }
        let cli = find_on_path(cmd).or_else(|| candidates.into_iter().find(|p| p.is_file()));
        let settings = h.join(dir);
        if cli.is_some() || settings.is_dir() {
            out.push(CodeEditor { name, cli, ext_dir: settings.join("extensions") });
        }
    }
    out
}

/// Runs an editor's command-line program, giving up after two minutes.
fn run_editor_cli(cli: &Path, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    use std::process::Stdio;
    let mut child = Command::new(cli)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {}: {}", cli.display(), e))?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut e, &mut err);
                }
                // The editor prints a stack trace and Node.js warnings; the line
                // starting with "Error" (or the first line) is the message.
                let lines: Vec<&str> = err.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
                let msg = lines
                    .iter()
                    .find(|l| l.starts_with("Error") || l.contains("Failed"))
                    .or(lines.first())
                    .copied()
                    .unwrap_or("no error message");
                return Err(format!("{} failed ({}): {}", cli.display(), status, msg));
            }
            Ok(None) if start.elapsed() > std::time::Duration::from_secs(120) => {
                let _ = child.kill();
                return Err(format!("{} did not finish within 2 minutes", cli.display()));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// The VS Code extension files, with paths relative to `editors/vscode/`.
fn vscode_files() -> Vec<(&'static str, &'static [u8])> {
    FILES.iter().filter_map(|(p, b)| p.strip_prefix("vscode/").map(|rel| (rel, *b))).collect()
}

fn sublime_dirs() -> Vec<PathBuf> {
    let h = home();
    let roots: Vec<PathBuf> = if cfg!(windows) {
        let appdata = env_dir("APPDATA").unwrap_or_else(|| h.join("AppData").join("Roaming"));
        vec![appdata.join("Sublime Text"), appdata.join("Sublime Text 3")]
    } else if cfg!(target_os = "macos") {
        let support = h.join("Library").join("Application Support");
        vec![support.join("Sublime Text"), support.join("Sublime Text 3")]
    } else {
        vec![h.join(".config").join("sublime-text"), h.join(".config").join("sublime-text-3")]
    };
    let mut out: Vec<PathBuf> = roots.iter().filter(|r| r.is_dir()).map(|r| r.join("Packages")).collect();
    if out.is_empty() && on_path("subl") {
        out.push(roots[0].join("Packages"));
    }
    out
}

fn vim_dirs() -> Vec<PathBuf> {
    let h = home();
    let mut out = Vec::new();
    let vim = if cfg!(windows) { h.join("vimfiles") } else { h.join(".vim") };
    if vim.is_dir() || on_path("vim") {
        out.push(vim);
    }
    let nvim = if cfg!(windows) {
        env_dir("LOCALAPPDATA").unwrap_or_else(|| h.join("AppData").join("Local")).join("nvim")
    } else {
        h.join(".config").join("nvim")
    };
    if nvim.is_dir() || on_path("nvim") {
        out.push(nvim);
    }
    out
}

// ---------- install ----------

fn write_tree(prefix: &str, dest: &Path) -> Result<(), String> {
    for (path, bytes) in FILES {
        let Some(rel) = path.strip_prefix(prefix) else { continue };
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {}", parent.display(), e))?;
        }
        std::fs::write(&target, bytes).map_err(|e| format!("cannot write {}: {}", target.display(), e))?;
    }
    Ok(())
}

fn old_extensions(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{EXT_ID}-")))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// After the editor installed the extension, removes folders of other Korr
/// versions that the editor does not know about (copies made by older versions of
/// `korr setup`). Folders listed in the editor's `extensions.json` are its own and
/// are left alone.
fn remove_stale_copies(ext_dir: &Path, current: &str) {
    let registry = std::fs::read_to_string(ext_dir.join("extensions.json")).unwrap_or_default();
    for old in old_extensions(ext_dir) {
        let Some(name) = old.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if name != current && !registry.contains(&format!("\"{name}\"")) {
            let _ = std::fs::remove_dir_all(&old);
        }
    }
}

fn ok(msg: impl std::fmt::Display) {
    println!("  + {}", msg);
}

fn install(o: &Options) -> Result<(), String> {
    println!("Korr {} setup\n", env!("CARGO_PKG_VERSION"));
    if o.binary {
        install_binary(o)?;
    }
    if o.editors {
        install_editors()?;
    }
    println!("\nDone. Open a new terminal and try:\n  korr -e 'print(\"Hello from Korr\")'\n  korr new myapp");
    Ok(())
}

fn install_binary(o: &Options) -> Result<(), String> {
    println!("Binary");
    let me = std::env::current_exe().map_err(|e| format!("cannot find this executable: {}", e))?;
    let dir = bin_dir(o);
    let target = dir.join(if cfg!(windows) { "korr.exe" } else { "korr" });
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("cannot create {}: {} (try --prefix ~/.local)", dir.display(), e))?;
    let same = me.canonicalize().ok().zip(target.canonicalize().ok()).is_some_and(|(a, b)| a == b);
    if !same {
        // Copy to a temporary name first, then rename: replacing a running
        // binary in place can fail, a rename never leaves a half-written file.
        let tmp = dir.join(format!(".korr-new-{}", std::process::id()));
        std::fs::copy(&me, &tmp)
            .map_err(|e| format!("cannot copy to {}: {} (try --prefix ~/.local)", dir.display(), e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
        }
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("cannot replace {}: {} (is korr running?)", target.display(), e));
        }
    }
    if cfg!(target_os = "macos") {
        // Files downloaded with a browser are quarantined; this copy is trusted by the user.
        let _ = Command::new("xattr").args(["-d", "com.apple.quarantine"]).arg(&target).output();
    }
    ok(target.display());
    add_to_path(&dir);
    Ok(())
}

fn add_to_path(dir: &Path) {
    let in_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d == dir));
    if in_path {
        return;
    }
    let shown = dir.display().to_string();
    if cfg!(windows) {
        // The user PATH lives in the registry; PowerShell edits it safely.
        let quoted = shown.replace('\'', "''");
        let script = format!(
            "$d='{quoted}'; $p=[Environment]::GetEnvironmentVariable('Path','User'); \
             if (-not $p) {{ $p='' }}; \
             if (($p -split ';') -notcontains $d) {{ [Environment]::SetEnvironmentVariable('Path', (($p.TrimEnd(';') + ';' + $d).TrimStart(';')), 'User') }}"
        );
        match Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).status() {
            Ok(s) if s.success() => ok(format!("added {} to your PATH (open a new terminal)", shown)),
            _ => println!("  ! add {} to your PATH (Settings > Environment variables)", shown),
        }
        return;
    }
    let line = format!("export PATH=\"{}:$PATH\"", shown);
    let h = home();
    let mut files = vec![h.join(".profile")];
    for rc in [".bashrc", ".zshrc"] {
        if h.join(rc).exists() {
            files.push(h.join(rc));
        }
    }
    if cfg!(target_os = "macos") && !h.join(".zshrc").exists() {
        files.push(h.join(".zshrc")); // the default macOS shell
    }
    for f in files {
        let current = std::fs::read_to_string(&f).unwrap_or_default();
        if current.contains(&line) {
            continue;
        }
        let text = format!(
            "{}{}# Added by korr setup\n{}\n",
            current,
            if current.is_empty() || current.ends_with('\n') { "" } else { "\n" },
            line
        );
        if std::fs::write(&f, text).is_ok() {
            ok(format!("added {} to PATH in {}", shown, f.display()));
        }
    }
    println!("    open a new terminal (or run: {}) to use korr", line);
}

fn install_editors() -> Result<(), String> {
    println!("Editor support");
    let mut found = false;
    let version = ext_version();
    let editors = code_editors();
    let vsix = if editors.iter().any(|e| e.cli.is_some()) {
        let path = std::env::temp_dir().join(format!("korr-lang-{}-{}.vsix", version, std::process::id()));
        crate::tools::vsix::build(&vscode_files())
            .and_then(|v| std::fs::write(&path, v).map_err(|e| e.to_string()))
            .map(|_| path)
            .map_err(|e| println!("  ! cannot build the VS Code extension package: {e}"))
            .ok()
    } else {
        None
    };
    let current = format!("{EXT_ID}-{version}");
    for ed in editors {
        found = true;
        // Nothing is deleted before the editor's own installer runs: removing the
        // folder of an installed extension while the editor is open makes it refuse
        // to reinstall ("Please restart VS Code before reinstalling").
        if let (Some(cli), Some(vsix)) = (&ed.cli, &vsix) {
            let args = [std::ffi::OsStr::new("--install-extension"), vsix.as_os_str(), std::ffi::OsStr::new("--force")];
            match run_editor_cli(cli, &args) {
                Ok(()) => {
                    remove_stale_copies(&ed.ext_dir, &current);
                    ok(format!("{}: extension {EXT_ID} {version} installed", ed.name));
                    continue;
                }
                Err(e) => {
                    println!("  ! {}: {}", ed.name, e);
                    if e.contains("restart") {
                        println!("    close every {} window, then run: korr setup --editors-only", ed.name);
                    }
                    println!("    copying the files instead");
                }
            }
        }
        // copies of other versions made by older versions of korr setup
        for old in old_extensions(&ed.ext_dir) {
            if old.file_name().is_some_and(|n| n.to_string_lossy() != current) {
                let _ = std::fs::remove_dir_all(&old);
            }
        }
        let dest = ed.ext_dir.join(&current);
        write_tree("vscode/", &dest)?;
        ok(format!("{}: extension copied to {}", ed.name, dest.display()));
    }
    if let Some(v) = vsix {
        let _ = std::fs::remove_file(v);
    }
    for dir in sublime_dirs() {
        found = true;
        let dest = dir.join("Korr");
        let _ = std::fs::remove_dir_all(&dest);
        write_tree("sublime/", &dest)?;
        ok(format!("Sublime Text: {}", dest.display()));
    }
    for dir in vim_dirs() {
        found = true;
        write_tree("vim/", &dir)?;
        ok(format!("Vim/Neovim: {}", dir.display()));
    }
    if found {
        println!("    reload your editor to load it (VS Code: Ctrl+Shift+P, Developer: Reload Window)");
    } else {
        println!("  - no supported editor found (VS Code, VSCodium, Cursor, Windsurf, Sublime Text, Vim, Neovim)");
        println!("    VS Code installed somewhere else? Run: korr setup --vsix korr.vsix");
        println!("    then in VS Code: Extensions view, ... menu, Install from VSIX");
    }
    Ok(())
}

// ---------- uninstall ----------

fn uninstall(o: &Options) -> Result<(), String> {
    println!("Removing Korr");
    if o.binary {
        let dir = bin_dir(o);
        let target = dir.join(if cfg!(windows) { "korr.exe" } else { "korr" });
        if target.exists() {
            match std::fs::remove_file(&target) {
                Ok(()) => ok(format!("removed {}", target.display())),
                Err(e) => println!("  ! cannot remove {}: {}", target.display(), e),
            }
        }
    }
    if o.editors {
        for ed in code_editors() {
            if let Some(cli) = &ed.cli {
                let args = [std::ffi::OsStr::new("--uninstall-extension"), std::ffi::OsStr::new(EXT_ID)];
                if run_editor_cli(cli, &args).is_ok() {
                    ok(format!("{}: extension removed", ed.name));
                }
            }
            for old in old_extensions(&ed.ext_dir) {
                if std::fs::remove_dir_all(&old).is_ok() {
                    ok(format!("removed {}", old.display()));
                }
            }
        }
        for dir in sublime_dirs() {
            let dest = dir.join("Korr");
            if dest.is_dir() && std::fs::remove_dir_all(&dest).is_ok() {
                ok(format!("removed {}", dest.display()));
            }
        }
        for dir in vim_dirs() {
            let mut removed = false;
            for (path, _) in FILES {
                if let Some(rel) = path.strip_prefix("vim/") {
                    removed |= std::fs::remove_file(dir.join(rel)).is_ok();
                }
            }
            if removed {
                ok(format!("removed Korr files from {}", dir.display()));
            }
        }
    }
    Ok(())
}
