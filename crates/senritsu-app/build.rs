fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../../installer/senritsu.ico");

        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Senritsu")
            .set("FileDescription", "Senritsu")
            .set("CompanyName", "Egehan Şımarık")
            .set("InternalName", "senritsu.exe")
            .set("OriginalFilename", "senritsu.exe");

        let icon_path = std::path::Path::new("../../installer/senritsu.ico");
        if icon_path.is_file() {
            res.set_icon("../../installer/senritsu.ico");
        }

        if let Err(err) = res.compile() {
            println!("cargo:warning=Failed to embed Windows executable metadata: {err}");
        }
    }
}
