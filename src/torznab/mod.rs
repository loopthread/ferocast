use crate::models::{ProxySettings, TorznabConfig};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TorznabResult {
    pub title: String,
    pub link: String,
    pub size: Option<u64>,
    pub seeders: Option<i64>,
    pub peers: Option<i64>,
    pub indexer: String,
    /// Lowercase info hash from the indexer's `infohash` attribute or the magnet link.
    #[serde(skip)]
    pub info_hash: Option<String>,
}

pub fn build_url(cfg: &TorznabConfig, query: &str) -> String {
    let mut base = cfg.host.trim().to_string();
    if !base.ends_with('/') {
        base.push('/');
    }
    let q = percent_encode(query);
    format!(
        "{}?t=search&q={}&apikey={}",
        base,
        q,
        percent_encode(&cfg.key)
    )
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub async fn search_one(
    cfg: TorznabConfig,
    query: String,
    proxy: ProxySettings,
) -> Result<Vec<TorznabResult>, String> {
    let name = if cfg.name.is_empty() {
        cfg.host.clone()
    } else {
        cfg.name.clone()
    };
    let url = build_url(&cfg, &query);
    let client = crate::http::client(&proxy)
        .map_err(|e| format!("{name}: cannot configure HTTP client: {e}"))?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("{name}: {}", e.without_url()))?;
    if !resp.status().is_success() {
        return Err(format!("{name}: HTTP {}", resp.status()));
    }
    let text = crate::http::response_text_limited(
        resp,
        crate::http::MAX_UPSTREAM_RESPONSE_BYTES,
        "Torznab response",
    )
    .await
    .map_err(|e| format!("{name}: {e}"))?;
    Ok(parse_rss(&text, &cfg.name))
}

/// Searches every configured indexer. Fails only when all of them fail; a
/// partial failure returns the results that did come back.
pub async fn search_all(
    settings: &crate::models::AppSettings,
    query: String,
) -> Result<Vec<TorznabResult>, String> {
    if settings.torznab_urls.is_empty() {
        return Ok(vec![]);
    }
    let count = settings.torznab_urls.len();
    let mut handles = vec![];
    for cfg in settings.torznab_urls.clone() {
        let q = query.clone();
        let proxy = settings.proxy.clone();
        handles.push(tokio::spawn(async move { search_one(cfg, q, proxy).await }));
    }
    let mut all = vec![];
    let mut errors = vec![];
    for h in handles {
        match h.await {
            Ok(Ok(res)) => all.extend(res),
            Ok(Err(e)) => errors.push(e),
            Err(e) => errors.push(e.to_string()),
        }
    }
    if errors.len() == count {
        return Err(errors.join("; "));
    }
    for e in &errors {
        tracing::warn!("torznab search failed: {e}");
    }
    Ok(all)
}

pub async fn test(cfg: TorznabConfig, proxy: &ProxySettings) -> Result<String, String> {
    let url = format!(
        "{}?t=caps&apikey={}",
        {
            let mut b = cfg.host.trim().to_string();
            if !b.ends_with('/') {
                b.push('/');
            }
            b
        },
        percent_encode(&cfg.key)
    );
    let client =
        crate::http::client(proxy).map_err(|e| format!("cannot configure HTTP client: {e}"))?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if resp.status().is_success() {
        Ok("ok".into())
    } else {
        Err(format!("http {}", resp.status()))
    }
}

fn parse_rss(xml: &str, indexer: &str) -> Vec<TorznabResult> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut in_item = false;
    let mut cur_field = String::new();
    let mut title = String::new();
    let mut link = String::new();
    let mut size: Option<u64> = None;
    let mut seeders: Option<i64> = None;
    let mut peers: Option<i64> = None;
    let mut attr_hash: Option<String> = None;
    let mut results = vec![];

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "item" {
                    in_item = true;
                    title.clear();
                    link.clear();
                    size = None;
                    seeders = None;
                    peers = None;
                    attr_hash = None;
                } else if in_item {
                    cur_field = name;
                }
            }
            Ok(Event::Text(t)) => {
                if in_item {
                    let text = t.unescape().map(|c| c.to_string()).unwrap_or_default();
                    match cur_field.as_str() {
                        "title" => title = text,
                        "link" => link = text,
                        "size" => size = text.parse().ok(),
                        "seeders" => seeders = text.parse().ok(),
                        "peers" => peers = text.parse().ok(),
                        _ => {}
                    }
                    // torznab attrs often in <torznab:attr name="seeders" value="..."/>
                }
            }
            Ok(Event::Empty(e)) => {
                if in_item {
                    let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    if name.ends_with("attr") {
                        let mut attr_name = String::new();
                        let mut attr_val = String::new();
                        for a in e.attributes().flatten() {
                            let k = String::from_utf8_lossy(a.key.as_ref()).to_string();
                            let v = a
                                .unescape_value()
                                .map(|c| c.to_string())
                                .unwrap_or_default();
                            if k == "name" {
                                attr_name = v;
                            } else if k == "value" {
                                attr_val = v;
                            }
                        }
                        match attr_name.as_str() {
                            "seeders" => seeders = attr_val.parse().ok(),
                            "peers" => peers = attr_val.parse().ok(),
                            "size" => size = attr_val.parse().ok(),
                            "infohash" => {
                                attr_hash = crate::services::torrent::info_hash_from_link(&attr_val)
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "item" {
                    in_item = false;
                    results.push(TorznabResult {
                        title: title.clone(),
                        link: link.clone(),
                        size,
                        seeders,
                        peers,
                        indexer: indexer.to_string(),
                        info_hash: attr_hash
                            .take()
                            .or_else(|| crate::services::torrent::info_hash_from_link(&link)),
                    });
                }
                cur_field.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    results
}

#[cfg(test)]
mod tests {
    use super::parse_rss;

    const HASH_A: &str = "1ADEAF7ECDAC21B745D061F3C11E70CFB8AE2B16";
    const HASH_B: &str = "137dbdc5967ceaacace9f39d384c513e9cac3308";

    #[test]
    fn reads_info_hash_from_attribute_or_magnet() {
        let xml = format!(
            r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
            <item>
              <title>One</title>
              <link>https://indexer.example/dl/1.torrent</link>
              <torznab:attr name="infohash" value="{HASH_A}"/>
            </item>
            <item>
              <title>Two</title>
              <link>magnet:?xt=urn:btih:{HASH_B}&amp;dn=two</link>
            </item>
            <item>
              <title>Three</title>
              <link>https://indexer.example/dl/3.torrent</link>
            </item>
            </channel></rss>"#
        );
        let results = parse_rss(&xml, "idx");
        assert_eq!(results.len(), 3);
        assert_eq!(
            results[0].info_hash.as_deref(),
            Some(HASH_A.to_ascii_lowercase().as_str())
        );
        assert_eq!(results[1].info_hash.as_deref(), Some(HASH_B));
        assert_eq!(results[2].info_hash, None);
    }
}
