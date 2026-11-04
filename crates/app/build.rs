fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        if std::path::Path::new("../../assets/icon.ico").exists() {
            res.set_icon("../../assets/icon.ico");
        }
        res.set("ProductName", "InstaConvert");
        res.set("FileDescription", "InstaConvert");
        res.set("CompanyName", "FastKiwi");
        let _ = res.compile();
    }
}
