fn main() {
    let path = std::env::args().nth(1).expect("path");
    let text = std::fs::read_to_string(path).expect("read");
    match migrator::migrate_settings(&text) {
        Ok(Some(migrated)) => {
            println!("MIGRATED:\n{migrated}");
        }
        Ok(None) => println!("NO_CHANGE"),
        Err(error) => println!("ERROR: {error:#}"),
    }
}
