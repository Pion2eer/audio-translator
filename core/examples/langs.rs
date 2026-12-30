//! Prints the languages every model file names, as JSON. `langs <dir with *.tzf> <silero_vad.onnx> <tinylid.bin>`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut files: Vec<_> = std::fs::read_dir(&a[1]).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "tzf")).collect();
    files.sort();
    let vad = &a[2];
    let out: Vec<String> = std::thread::scope(|s| {
        let hs: Vec<_> = files.iter().map(|p| s.spawn(move || {
            let m = tinyasr::Models::load_file(p, vad).unwrap();
            format!("{:?}: {:?}", p.file_name().unwrap(), m.langs())
        })).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    println!("{}", out.join(",\n"));
    let lid = tinyasr::lid::Model::from_file(&a[3]).unwrap();
    println!("LID {:?}", lid.languages());
}
