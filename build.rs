fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "RT Link");
        res.set("FileDescription", "RT Link — Contrôle à distance pour RT One");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Impossible d'intégrer l'icône Windows : {e}");
        }
    }
}
