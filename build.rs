use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-env-changed=UACWT_NO_ADMIN");

    // GNU 工具链没有 rc.exe，用 mingw 的 windres 把 manifest / 图标 / 版本信息
    // 编成 COFF 对象再链接。设 UACWT_NO_ADMIN=1 可跳过清单，方便开发时不弹 UAC。
    let admin = env::var("UACWT_NO_ADMIN").is_err();
    if admin && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        embed_manifest_gnu();
    }
}

fn embed_manifest_gnu() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("缺少 OUT_DIR"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("缺少 CARGO_MANIFEST_DIR"));
    let rc_path = out_dir.join("manifest.rc");
    let obj_path = out_dir.join("manifest.o");

    // 版本号直接取 Cargo.toml，避免两处手改不同步
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    let file_version = format!("{major},{minor},{patch},0");

    let rc = format!(
        r#"1 24 "app.manifest"

1 ICON "icon.ico"

1 VERSIONINFO
FILEVERSION {file_version}
PRODUCTVERSION {file_version}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "FileDescription", "NO_UAC\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "NO_UAC\0"
            VALUE "OriginalFilename", "NO_UAC.exe\0"
            VALUE "ProductName", "NO_UAC\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    fs::write(&rc_path, rc).expect("写入 manifest.rc 失败");

    let status = Command::new("windres")
        .arg("-I")
        .arg(&manifest_dir)
        .arg(&rc_path)
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&obj_path)
        .status()
        .expect("找不到 windres：请把 mingw-w64 的 bin 目录加入 PATH");

    assert!(status.success(), "windres 编译 app.manifest 失败");

    println!("cargo:rustc-link-arg={}", obj_path.display());
}
