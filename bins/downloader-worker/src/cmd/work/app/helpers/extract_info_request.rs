use app_actions::extractors::ExtractInfoRequest;
use app_peer_comms::message::v1::common::file::FileUrl;

pub fn file_url_to_extract_info_request(
    file_url: &FileUrl,
) -> Result<ExtractInfoRequest, http::method::InvalidMethod> {
    let method = file_url.method.parse::<http::Method>()?;
    let headers = file_url.headers.iter().filter_map(|h| {
        let k = h.key.parse::<http::header::HeaderName>().ok()?;
        let v = h.value.parse::<http::header::HeaderValue>().ok()?;

        Some((k, v))
    });

    Ok(
        app_actions::extractors::ExtractInfoRequest::new(file_url.url.clone())
            .with_method(method)
            .with_headers(headers),
    )
}
