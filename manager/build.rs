use std::fmt::Write;
use std::path::Path;

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).unwrap();
    list_files();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=ui/llm-manager.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("ui/llm-manager.ico").set("ProductName", "LLM Manager").set("FileDescription", "LLM Manager");
        resource.compile().unwrap();
    }
}

/// The files of the repository that src/files.rs carries.
fn list_files() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut names = Vec::new();
    for name in ["install.mjs", "package.json", "LICENSE", "harness", "client", "server", "manager/ui/llm-manager.png"] {
        println!("cargo:rerun-if-changed={}", repository.join(name).display());
        collect(repository, name, &mut names);
    }
    names.sort();
    let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for name in names {
        writeln!(code, "    ({name:?}, include_bytes!({:?})),", repository.join(&name).display().to_string()).unwrap();
    }
    code.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("files.rs"), code).unwrap();
}

fn collect(repository: &Path, name: &str, names: &mut Vec<String>) {
    let path = repository.join(name);
    if path.is_file() {
        names.push(name.to_owned());
    } else if path.file_name().is_some_and(|n| n != "test") {
        for entry in std::fs::read_dir(path).unwrap() {
            collect(repository, &format!("{name}/{}", entry.unwrap().file_name().to_string_lossy()), names);
        }
    }
}
