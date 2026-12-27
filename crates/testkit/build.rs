//! Puts the sample attachments into one folder. A name with a quote is part of them, and Windows
//! can neither have such a file nor check one out, so git does not hold it: it is made here.

use std::{env, error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=files");
    let folder = Path::new(&env::var("OUT_DIR")?).join("files");
    fs::create_dir_all(&folder)?;
    for file in fs::read_dir("files")? {
        let file = file?;
        fs::copy(file.path(), folder.join(file.file_name()))?;
    }
    if env::var_os("CARGO_CFG_UNIX").is_some() {
        fs::write(folder.join("quote\"d.txt"), "q")?;
    }
    Ok(())
}
