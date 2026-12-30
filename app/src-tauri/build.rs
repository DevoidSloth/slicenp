fn main() {
    // Profile packs are optional and not part of the repository, but the bundler needs the folder.
    std::fs::create_dir_all("../../packs").ok();
    tauri_build::build();
}
