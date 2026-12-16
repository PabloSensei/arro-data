//! The releases of Arro Data: their names, their product address and the notice on a
//! system without a release of its own.

use super::test_server::{Answer, TestServer};
use super::*;

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn supported_platform() -> Option<Platform> {
    Platform::current().filter(|platform| Product::ArroData.supports(*platform))
}

fn release_json(tag: &str, prerelease: bool, assets: &[(&str, &str)]) -> String {
    let assets: Vec<String> = assets
        .iter()
        .map(|(name, url)| format!(r#"{{"name":"{name}","browser_download_url":"{url}"}}"#))
        .collect();
    format!(
        r#"{{"tag_name":"{tag}","name":"Arro Data {tag}","body":"Notes","html_url":"https://example.test/release","prerelease":{prerelease},"draft":false,"assets":[{}]}}"#,
        assets.join(",")
    )
}

#[test]
fn the_arro_data_product_names_its_releases() {
    assert_eq!(Product::ArroData.name(), "Arro Data");
    assert_eq!(
        Product::ArroData.releases_url(),
        "https://api.github.com/repos/PabloSensei/arro-data/releases/latest"
    );
    assert_eq!(Product::ArroData.asset_prefix(), "arro-data");
    assert_eq!(Product::Arro.releases_url(), RELEASES_URL);
    assert_eq!(Product::Arro.asset_prefix(), "arro");
    assert_eq!(Product::for_name("Arro Data"), Product::ArroData);
    assert_eq!(Product::for_name("Arro"), Product::Arro);
}

#[test]
fn arro_data_supports_only_windows_and_linux() {
    for platform in Platform::ALL {
        assert!(Product::Arro.supports(platform), "{}", platform.name());
    }
    assert!(Product::ArroData.supports(Platform::WindowsX86_64));
    assert!(Product::ArroData.supports(Platform::LinuxX86_64));
    assert!(!Product::ArroData.supports(Platform::MacosAarch64));
    assert!(!Product::ArroData.supports(Platform::MacosX86_64));
}

#[test]
fn the_assets_of_arro_data_are_named_after_the_product() {
    let version = version("0.5.0");
    assert_eq!(
        archive_name_for_product(Product::ArroData, &version, Some(Platform::WindowsX86_64)),
        Some("arro-data-0.5.0-windows-x86_64.zip".to_owned())
    );
    assert_eq!(
        archive_name_for_product(Product::ArroData, &version, Some(Platform::LinuxX86_64)),
        Some("arro-data-0.5.0-linux-x86_64.tar.gz".to_owned())
    );
    for platform in [Platform::MacosAarch64, Platform::MacosX86_64] {
        assert_eq!(
            archive_name_for_product(Product::ArroData, &version, Some(platform)),
            None,
            "{}",
            platform.name()
        );
    }
    assert_eq!(Product::ArroData.archive_name_for(&version, None), None);
    assert_eq!(
        Product::ArroData.image_name(&version),
        "arro-data-0.5.0-x86_64.AppImage"
    );
}

#[test]
fn an_arro_data_release_is_parsed_with_the_assets_of_the_product() {
    let tag = "v0.5.0";
    let version = version("0.5.0");
    let Some(platform) = supported_platform() else {
        // A system without an Arro Data release has nothing to update to.
        let json = release_json(
            tag,
            false,
            &[
                (
                    "arro-data-0.5.0-macos-aarch64.zip",
                    "https://example.test/archive.zip",
                ),
                (
                    "arro-data-0.5.0-macos-aarch64.zip.sha256",
                    "https://example.test/archive.zip.sha256",
                ),
            ],
        );
        assert_eq!(parse_release_for(Product::ArroData, &json).unwrap(), None);
        return;
    };
    let archive = archive_name_for_product(Product::ArroData, &version, Some(platform))
        .expect("the archive of this platform");
    let checksum = format!("{archive}.sha256");
    let json = release_json(
        tag,
        false,
        &[
            (&archive, "https://example.test/archive.zip"),
            (&checksum, "https://example.test/archive.zip.sha256"),
        ],
    );
    let release = parse_release_for(Product::ArroData, &json)
        .unwrap()
        .expect("a release of Arro Data");
    assert_eq!(release.version, version);
    assert_eq!(release.tag, tag);
    assert_eq!(release.archive.name, archive);
    assert_eq!(release.checksum.name, checksum);
}

#[test]
fn an_arro_data_release_does_not_take_an_arro_archive() {
    let Some(platform) = supported_platform() else {
        return;
    };
    let version = version("0.5.0");
    let archive = archive_name_for_product(Product::Arro, &version, Some(platform))
        .expect("the Arro archive of this platform");
    let checksum = format!("{archive}.sha256");
    let json = release_json(
        "v0.5.0",
        false,
        &[
            (&archive, "https://example.test/archive.zip"),
            (&checksum, "https://example.test/archive.zip.sha256"),
        ],
    );
    let error = parse_release_for(Product::ArroData, &json).unwrap_err();
    assert!(matches!(error, Error::MissingAsset(_)), "{error}");
}

#[test]
fn a_draft_or_prerelease_of_arro_data_is_skipped() {
    let Some(platform) = supported_platform() else {
        return;
    };
    let version = version("0.5.0");
    let archive = archive_name_for_product(Product::ArroData, &version, Some(platform))
        .expect("the archive of this platform");
    let checksum = format!("{archive}.sha256");
    let assets = [
        (archive.as_str(), "https://example.test/archive.zip"),
        (&checksum, "https://example.test/archive.zip.sha256"),
    ];
    for (tag, prerelease) in [("v0.5.0", true), ("v0.5.0-beta.1", false)] {
        let json = release_json(tag, prerelease, &assets);
        assert_eq!(parse_release_for(Product::ArroData, &json).unwrap(), None);
    }
}

#[test]
fn the_notice_on_a_system_without_an_arro_data_release_names_the_product() {
    let notice = manual_check_notice_for(Product::ArroData, Some(Platform::MacosAarch64))
        .expect("a notice for a system without a release");
    assert_eq!(notice, NO_RELEASE_NOTICE_ARRO_DATA);
    assert!(notice.contains("Arro Data"), "{notice}");
    assert!(notice.contains("from source"), "{notice}");
    assert_eq!(
        manual_check_notice_for(Product::ArroData, Some(Platform::WindowsX86_64)),
        None
    );
    assert_eq!(
        manual_check_notice_for(Product::ArroData, Some(Platform::LinuxX86_64)),
        None
    );
    assert_eq!(
        manual_check_notice_for(Product::Arro, Some(Platform::MacosX86_64)),
        None
    );
}

#[test]
fn an_update_source_of_arro_data_checks_and_downloads_its_release() {
    let payload = b"new release of Arro Data".to_vec();
    let hash = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(&payload);
        format!("{:x}", hasher.finalize())
    };
    let body = payload.clone();
    let server = TestServer::start(move |address| {
        let version = version("0.5.0");
        let archive = match supported_platform() {
            Some(platform) => archive_name_for_product(Product::ArroData, &version, Some(platform))
                .unwrap_or_else(|| "arro-data-0.5.0-windows-x86_64.zip".to_owned()),
            None => "arro-data-0.5.0-windows-x86_64.zip".to_owned(),
        };
        let checksum = format!("{archive}.sha256");
        let json = release_json(
            "v0.5.0",
            false,
            &[
                (&archive, &format!("http://{address}/archive.zip")),
                (&checksum, &format!("http://{address}/archive.zip.sha256")),
            ],
        );
        vec![
            ("/latest".into(), Answer::text(json)),
            ("/archive.zip".into(), Answer::Body(body.clone())),
            (
                "/archive.zip.sha256".into(),
                Answer::text(format!("{hash}  arro-data.zip\n")),
            ),
        ]
    });
    let source = UpdateSource::with_product_url(Product::ArroData, server.url("/latest"));
    assert_eq!(source.product(), Product::ArroData);
    assert_eq!(source.url(), server.url("/latest"));
    if supported_platform().is_none() {
        assert_eq!(source.check(&version("0.4.0")).unwrap(), None);
        return;
    }
    let release = source
        .check(&version("0.4.0"))
        .unwrap()
        .expect("a newer release of Arro Data");
    assert_eq!(release.version, version("0.5.0"));
    assert_eq!(release.archive.name, {
        let platform = supported_platform();
        archive_name_for_product(Product::ArroData, &version("0.5.0"), platform)
            .expect("the archive of this platform")
    });
    let dir = test_support::scratch("updater-data-download");
    let downloaded = source.download(&release, &dir).unwrap();
    assert!(downloaded.is_file());
    assert_eq!(fs::read(&downloaded).unwrap(), payload);
}
