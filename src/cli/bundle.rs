//! `korr build`: bundles a program and every module it imports into a copy of
//! the korr executable. The payload is appended to the executable:
//! `[count][key len][key][source len][source]... [payload len: u64][KORRBNDL]`.
//! At start-up `read_bundle` looks for that trailer and runs the program.

use super::*;

pub(super) const BUNDLE_MAGIC: &[u8; 8] = b"KORRBNDL";
/// Bundle entries mapping a package name to its module key.
pub const PKG_KEY: &str = "\0pkg/";

fn collect_imports(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Import(p, _) => out.push(p.to_string()),
            StmtKind::If(_, a, b) => {
                collect_imports(a, out);
                if let Some(b) = b {
                    collect_imports(b, out);
                }
            }
            StmtKind::While(_, b) | StmtKind::For(_, _, _, b) => collect_imports(b, out),
            StmtKind::Fn(_, d) => collect_imports(&d.body, out),
            StmtKind::Impl(_, ms) => {
                for m in ms {
                    collect_imports(&m.body, out);
                }
            }
            StmtKind::Try(a, c, f) => {
                collect_imports(a, out);
                if let Some((_, c)) = c {
                    collect_imports(c, out);
                }
                if let Some(f) = f {
                    collect_imports(f, out);
                }
            }
            _ => {}
        }
    }
}

pub(super) fn build(args: &[String]) -> i32 {
    let Some(main_path) = args.first() else { return usage_error("korr build <file.krr> [-o output]") };
    let mut output: Option<String> = None;
    let mut runtime: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                output = args.get(i + 1).cloned();
                i += 1;
            }
            "--runtime" => {
                runtime = args.get(i + 1).cloned();
                i += 1;
            }
            other => {
                eprintln!("error: unknown option '{}' (expected -o <file> or --runtime <korr binary>)", other);
                return 2;
            }
        }
        i += 1;
    }
    let main_file = Path::new(main_path);
    let root = main_file.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let main_key = main_file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();

    // Compile every reachable module first so a bundle never contains broken code.
    let it = Interp::new(Vec::new());
    let mut files: Vec<(String, String)> = Vec::new();
    let mut packages: Vec<(String, String)> = Vec::new();
    let mut queue = vec![main_key.clone()];
    while let Some(key) = queue.pop() {
        if files.iter().any(|(k, _)| *k == key) {
            continue;
        }
        let disk = root.join(&key);
        let src = match read_source(&disk.to_string_lossy()) {
            Ok(s) => s,
            Err(c) => return c,
        };
        let mut resolver = it.new_resolver();
        let ast = match it.compile(&src, &mut resolver) {
            Ok((ast, _)) => ast,
            Err(mut e) => {
                e.file = Some(disk.to_string_lossy().to_string());
                eprint!("{}", e.render(Some(&src)));
                return 1;
            }
        };
        let mut imports = Vec::new();
        collect_imports(&ast, &mut imports);
        let parent = Path::new(&key).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for imp in imports {
            if pkg::is_package_import(&imp) {
                // korr_modules/<name>/<entry>, relative to the project folder
                let abs_root =
                    std::fs::canonicalize(if root.as_os_str().is_empty() { Path::new(".") } else { root.as_path() })
                        .unwrap_or_else(|_| root.clone());
                let Some(dir) = pkg::find_package(&abs_root.join(&parent), &imp) else {
                    eprintln!("error: package '{}' (imported in {}) is not installed; run 'korr install'", imp, key);
                    return 1;
                };
                let entry = dir.join(pkg::entry_of(&dir));
                let rel = entry.strip_prefix(&abs_root).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
                match rel {
                    Some(k) => {
                        if !packages.iter().any(|(n, _)| *n == imp) {
                            packages.push((imp.clone(), k.clone()));
                        }
                        queue.push(k);
                    }
                    None => {
                        eprintln!(
                            "error: package '{}' is installed outside the project folder; run 'korr install' in the project",
                            imp
                        );
                        return 1;
                    }
                }
                continue;
            }
            match normalize_path(&parent.join(&imp)) {
                Some(k) => queue.push(k),
                None => {
                    eprintln!("error: import '{}' in {} points outside the project folder", imp, key);
                    return 1;
                }
            }
        }
        files.push((key, src));
    }
    // main module first
    files.sort_by_key(|(k, _)| *k != main_key);
    // package name -> module key (looked up by `import "name"` at run time)
    for (name, key) in packages {
        files.push((format!("{}{}", PKG_KEY, name), key));
    }

    let mut archive = Vec::new();
    archive.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (k, s) in &files {
        archive.extend_from_slice(&(k.len() as u32).to_le_bytes());
        archive.extend_from_slice(k.as_bytes());
        archive.extend_from_slice(&(s.len() as u32).to_le_bytes());
        archive.extend_from_slice(s.as_bytes());
    }
    // The base executable: this korr binary, or another platform's korr
    // binary given with --runtime (cross-bundling, e.g. for Windows).
    let runtime_path = match &runtime {
        Some(p) => PathBuf::from(p),
        None => match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("error: cannot locate the korr executable: {}", e);
                return 1;
            }
        },
    };
    let mut exe = match std::fs::read(&runtime_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: cannot read runtime '{}': {}", runtime_path.display(), e);
            return 1;
        }
    };
    // If the runtime is itself a bundle, strip the old payload first.
    if exe.len() >= 16 && &exe[exe.len() - 8..] == BUNDLE_MAGIC {
        let len = u64::from_le_bytes(exe[exe.len() - 16..exe.len() - 8].try_into().unwrap()) as usize;
        exe.truncate(exe.len().saturating_sub(16 + len));
    }
    let windows_target =
        runtime_path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) || (runtime.is_none() && cfg!(windows));
    let out_name = output.unwrap_or_else(|| {
        let stem = main_file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "app".into());
        if windows_target { format!("{}.exe", stem) } else { stem }
    });
    let mut bytes = exe;
    bytes.extend_from_slice(&archive);
    bytes.extend_from_slice(&(archive.len() as u64).to_le_bytes());
    bytes.extend_from_slice(BUNDLE_MAGIC);
    if let Err(e) = std::fs::write(&out_name, &bytes) {
        eprintln!("error: cannot write '{}': {}", out_name, e);
        return 1;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&out_name, std::fs::Permissions::from_mode(0o755));
    }
    println!("built {} ({} module(s), {:.1} MB)", out_name, files.len(), bytes.len() as f64 / 1_048_576.0);
    0
}

pub(super) fn read_bundle() -> Option<(String, HashMap<String, String>)> {
    let exe = std::env::current_exe().ok()?;
    let mut f = std::fs::File::open(exe).ok()?;
    let size = f.metadata().ok()?.len();
    if size < 16 {
        return None;
    }
    f.seek(SeekFrom::End(-16)).ok()?;
    let mut footer = [0u8; 16];
    f.read_exact(&mut footer).ok()?;
    if &footer[8..] != BUNDLE_MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(footer[..8].try_into().ok()?);
    if len + 16 > size {
        return None;
    }
    f.seek(SeekFrom::End(-16 - len as i64)).ok()?;
    let mut data = vec![0u8; len as usize];
    f.read_exact(&mut data).ok()?;
    let mut pos = 0usize;
    let take_u32 = |data: &[u8], pos: &mut usize| -> Option<usize> {
        let v = u32::from_le_bytes(data.get(*pos..*pos + 4)?.try_into().ok()?) as usize;
        *pos += 4;
        Some(v)
    };
    let count = take_u32(&data, &mut pos)?;
    let mut files = HashMap::new();
    let mut main_key = None;
    for _ in 0..count {
        let kl = take_u32(&data, &mut pos)?;
        let key = String::from_utf8(data.get(pos..pos + kl)?.to_vec()).ok()?;
        pos += kl;
        let sl = take_u32(&data, &mut pos)?;
        let src = String::from_utf8(data.get(pos..pos + sl)?.to_vec()).ok()?;
        pos += sl;
        main_key.get_or_insert_with(|| key.clone());
        files.insert(key, src);
    }
    Some((main_key?, files))
}

pub(super) fn run_bundle(main_key: String, files: HashMap<String, String>, args: Vec<String>) -> i32 {
    let mut it = Interp::new(args.clone());
    let src = files.get(&main_key).cloned().unwrap_or_default();
    it.program = Some(std::sync::Arc::new(crate::runtime::workers::ProgramSpec {
        src: src.clone(),
        file: main_key.clone(),
        args,
        bundle: Some(files.clone()),
    }));
    it.bundle = Some(Rc::new(files));
    match it.run_main(&src, &main_key) {
        Ok(_) => 0,
        Err(e) => {
            report(&it, &e);
            1
        }
    }
}

// ---------- project scaffolding (korr new) ----------
