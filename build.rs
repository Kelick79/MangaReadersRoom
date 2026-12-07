fn main() {
    println!("cargo:rerun-if-changed=packaging/icons/app.ico");
    // Embed the app icon in the Windows exe. Failure (e.g. no resource compiler when
    // cross-checking from Linux) only costs the icon, so it is a warning, not an error.
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/icons/app.ico");
        res.set("ProductName", "Manga Readers Room");
        res.set("FileDescription", "Manga Readers Room");
        res.set("CompanyName", "Kelick - Directed by Human");
        res.set("LegalCopyright", "© 2026 Kelick - Directed by Human");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed the exe icon: {e}");
        }
    }
}
