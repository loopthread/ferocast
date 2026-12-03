use utoipa::OpenApi;

fn main() {
    let spec = ferocast::openapi::ApiDoc::openapi();
    println!(
        "{}",
        spec.to_pretty_json()
            .expect("OpenAPI document must serialize as JSON")
    );
}
