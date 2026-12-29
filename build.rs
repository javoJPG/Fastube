//! Incrusta en `fastube.exe` el icono, el manifiesto y los datos de versión.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/fastube.manifest");
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set_manifest_file("assets/fastube.manifest")
        .set("ProductName", "Fastube")
        // Es el nombre que enseña el Administrador de tareas.
        .set("FileDescription", "Fastube")
        .compile()
}
