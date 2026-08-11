#[tokio::main(worker_threads = 2)]
async fn main() {
    if let Err(error) = cinder::run().await {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
