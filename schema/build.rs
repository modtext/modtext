fn main() {
    // Generated code lands in `${OUT_DIR}/flatbuffers` and is `include!`d from src/lib.rs.
    flatbuffers_build::BuilderOptions::new_with_files(["flatbuffers/storage.fbs"])
        .compile()
        .expect("flatbuffer compilation failed");
}
