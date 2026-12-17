use url::Url;

#[derive(Debug)]
pub struct DomainParser;
impl DomainParser {
    #[must_use]
    pub fn domain(url: &Url) -> Option<addr::domain::Name<'_>> {
        url.domain().and_then(|x| addr::parse_domain_name(x).ok())
    }

    /// Get the root domain (the registrable part)
    #[must_use]
    pub fn domain_root(url: &Url) -> Option<&str> {
        Self::domain(url).and_then(|x| x.root())
    }
}
