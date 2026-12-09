fn main() {
    // The permission watchers' compiled script is embedded by `src/watchers.rs` (include_str!). It is built by
    // `pnpm build:watchers` (the Tauri dev and build commands run it too) and is not committed.
    let watchers = "watchers-dist/watchers.js";
    println!("cargo:rerun-if-changed={watchers}");
    if !std::path::Path::new(watchers).exists() {
        panic!("{watchers} is missing: run `pnpm build:watchers` in the example folder first");
    }
    let windows = tauri_build::WindowsAttributes::new().app_manifest(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*" />
    </dependentAssembly>
  </dependency>
  <asmv3:application xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>"#,
    );
    // `rfd` with `common-controls-v6` imports `TaskDialogIndirect`, which only Common Controls 6 has. The application
    // asks for version 6 in the manifest above; the library's unit-test executable carries no manifest, so Windows refused
    // to start it (0xc0000139, STATUS_ENTRYPOINT_NOT_FOUND, `task test` 2026-12-02). Delay-loading comctl32 resolves the
    // import at its first call instead of at start, so the tests start and the application is unchanged.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:comctl32.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows)).expect("Tauri build configuration failed");
}
