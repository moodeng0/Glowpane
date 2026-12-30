//! Puts the icon, the version number and the notes for Windows inside Glowpane.exe.

fn main() {
    // "PerMonitorV2" keeps everything sharp on zoomed-in screens. "asInvoker" means no administrator permission.
    const NOTES: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
  </windowsSettings></application>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>"#;

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/logo.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/logo.ico")
        .set("ProductName", "Glowpane")
        .set("FileDescription", "Glowpane")
        .set("CompanyName", "Glowpane")
        .set("LegalCopyright", "Free and open source (GPL-3.0), github.com/moodeng0/Glowpane")
        .set("OriginalFilename", "Glowpane.exe")
        .set_manifest(NOTES)
        .compile()
        .expect("couldn't add the icon and version");
}
