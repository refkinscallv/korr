//! Builds the VS Code extension package (`.vsix`) from the editor files embedded
//! in the binary, so `korr setup` can install it with the editor's own command
//! (`code --install-extension`). A VSIX is a ZIP file with
//! `extension.vsixmanifest`, `[Content_Types].xml` and the extension under
//! `extension/`. Files are stored uncompressed, which every VSIX reader accepts.

use crate::runtime::value::Value;

/// CRC-32 (IEEE), as required by the ZIP format.
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for b in data {
        crc = table[((crc ^ *b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// A minimal ZIP writer (method 0, "stored").
fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    const DOS_DATE: u16 = (1 << 5) | 1; // 1980-01-01
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let header = |sig: u32, central_entry: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central_entry {
                h.extend_from_slice(&20u16.to_le_bytes()); // version made by
            }
            h.extend_from_slice(&20u16.to_le_bytes()); // version needed
            h.extend_from_slice(&0x0800u16.to_le_bytes()); // flags: UTF-8 names
            h.extend_from_slice(&0u16.to_le_bytes()); // method: stored
            h.extend_from_slice(&0u16.to_le_bytes()); // time
            h.extend_from_slice(&DOS_DATE.to_le_bytes());
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // extra length
            if central_entry {
                h.extend_from_slice(&0u16.to_le_bytes()); // comment length
                h.extend_from_slice(&0u16.to_le_bytes()); // disk number
                h.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
                h.extend_from_slice(&0u32.to_le_bytes()); // external attributes
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(header(0x0403_4b50, false));
        out.extend_from_slice(data);
        central.extend(header(0x0201_4b50, true));
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend(central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]); // disk numbers
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment length
    out
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn field(pkg: &Value, key: &str) -> String {
    match pkg {
        Value::Map(m) => m.borrow().get(key).map(|v| v.to_display()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The `.vsix` bytes for the given extension files (`path below editors/vscode`, contents).
pub fn build(files: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let manifest =
        files.iter().find(|(p, _)| *p == "package.json").ok_or("package.json missing from the editor files")?.1;
    let pkg = crate::stdlib::json::decode(&String::from_utf8_lossy(manifest))
        .map_err(|_| "package.json is not valid JSON".to_string())?;
    let engine = match &pkg {
        Value::Map(m) => match m.borrow().get("engines") {
            Some(e) => field(e, "vscode"),
            None => String::new(),
        },
        _ => String::new(),
    };
    let vsixmanifest = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011" xmlns:d="http://schemas.microsoft.com/developer/vsx-schema-design/2011">
  <Metadata>
    <Identity Language="en-US" Id="{id}" Version="{version}" Publisher="{publisher}" />
    <DisplayName>{name}</DisplayName>
    <Description xml:space="preserve">{description}</Description>
    <Categories>Programming Languages,Snippets</Categories>
    <GalleryFlags>Public</GalleryFlags>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="{engine}" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value="workspace" />
    </Properties>
    <Icon>extension/icons/korr.png</Icon>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code" />
  </Installation>
  <Dependencies />
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true" />
    <Asset Type="Microsoft.VisualStudio.Services.Icons.Default" Path="extension/icons/korr.png" Addressable="true" />
  </Assets>
</PackageManifest>
"#,
        id = xml_escape(&field(&pkg, "name")),
        version = xml_escape(&field(&pkg, "version")),
        publisher = xml_escape(&field(&pkg, "publisher")),
        name = xml_escape(&field(&pkg, "displayName")),
        description = xml_escape(&field(&pkg, "description")),
        engine = xml_escape(if engine.is_empty() { "*" } else { &engine }),
    );
    let content_types = r#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension=".vsixmanifest" ContentType="text/xml" />
  <Default Extension=".json" ContentType="application/json" />
  <Default Extension=".js" ContentType="application/javascript" />
  <Default Extension=".md" ContentType="text/markdown" />
  <Default Extension=".txt" ContentType="text/plain" />
  <Default Extension=".krr" ContentType="text/plain" />
  <Default Extension=".png" ContentType="image/png" />
  <Default Extension=".svg" ContentType="image/svg+xml" />
</Types>
"#;
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), content_types.as_bytes().to_vec()),
        ("extension.vsixmanifest".into(), vsixmanifest.into_bytes()),
    ];
    for (path, data) in files {
        // every file needs an extension with a content type
        let name = if *path == "LICENSE" { "LICENSE.txt".to_string() } else { path.to_string() };
        entries.push((format!("extension/{name}"), data.to_vec()));
    }
    Ok(zip(&entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_standard() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn package_has_manifest_and_files() {
        let pkg = br#"{"name":"korr-lang","publisher":"korr","version":"1.2.3","displayName":"Korr","description":"x & y","engines":{"vscode":"^1.75.0"}}"#;
        let v = build(&[("package.json", pkg), ("extension.js", b"// js")]).unwrap();
        let text = String::from_utf8_lossy(&v);
        assert!(v.starts_with(b"PK\x03\x04"));
        assert!(text.contains(r#"Id="korr-lang" Version="1.2.3" Publisher="korr""#));
        assert!(text.contains("x &amp; y"));
        assert!(text.contains("extension/extension.js"));
    }
}
