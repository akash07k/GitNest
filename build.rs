fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest = embed_manifest::new_manifest("GitNest")
            .supported_os(
                embed_manifest::manifest::SupportedOS::Windows10
                    ..=embed_manifest::manifest::SupportedOS::Windows10,
            )
            .dpi_awareness(embed_manifest::manifest::DpiAwareness::PerMonitorV2)
            .long_path_aware(embed_manifest::manifest::Setting::Enabled);
        embed_manifest::embed_manifest(manifest).expect("embedding the GitNest Windows manifest");
        winres::WindowsResource::new()
            .set("ProductName", "GitNest")
            .set("InternalName", "GitNest")
            .set("OriginalFilename", "gitnest.exe")
            .set("FileDescription", "GitNest GitHub repository synchronizer")
            .compile()
            .expect("embedding GitNest Windows version information");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
