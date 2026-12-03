use crate::exec::run_cmd;
use crate::telemetry::is_valid_unit_name;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
#[cfg(feature = "release-pack")]
use qbsdiff::Bsdiff;
use qbsdiff::Bspatch;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tracing::{info, warn};

pub const DEFAULT_GITHUB_REPO: &str = "veritaswiki/ops-console";
pub const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
pub const MANIFEST_ASSET_NAME: &str = "release-manifest.json";
pub const SHA256SUMS_ASSET_NAME: &str = "SHA256SUMS";

const MANIFEST_SCHEMA_VERSION: u32 = 1;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 64 * 1024 * 1024;
const IO_BUF_BYTES: usize = 64 * 1024;
const DELTA_MIN_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub version: String,
    pub tag: String,
    pub published_at: DateTime<Utc>,
    pub artifacts: Vec<ReleaseArtifact>,
    #[serde(default)]
    pub deltas: Vec<ReleaseDelta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseArtifact {
    pub component: String,
    pub platform: String,
    pub asset_name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseDelta {
    pub component: String,
    pub platform: String,
    pub asset_name: String,
    pub from_version: String,
    pub from_sha256: String,
    pub patch_size: u64,
    pub patch_sha256: String,
    pub to_size: u64,
    pub to_sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone)]
pub struct ServiceRestartSpec {
    pub unit: String,
    pub user_scope: bool,
}

#[derive(Debug, Clone)]
pub struct SelfUpdateRequest {
    pub component: String,
    pub current_version: String,
    pub repo: String,
    pub api_base: String,
    pub target_version: Option<String>,
    pub check_only: bool,
    pub rollback: bool,
    pub bin_path: Option<PathBuf>,
    pub restart_service: Option<ServiceRestartSpec>,
    pub github_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateTransferMode {
    Delta,
    Full,
    FallbackFull,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateOutcome {
    UpToDate {
        current_version: String,
        latest_version: String,
    },
    Available {
        current_version: String,
        target_version: String,
        transfer_mode: UpdateTransferMode,
        download_bytes: u64,
        full_bytes: u64,
    },
    Updated {
        from_version: String,
        to_version: String,
        transfer_mode: UpdateTransferMode,
        downloaded_bytes: u64,
        binary_path: PathBuf,
        backup_path: PathBuf,
        restarted_unit: Option<String>,
    },
    RolledBack {
        restored_version: String,
        binary_path: PathBuf,
        restarted_unit: Option<String>,
    },
}

impl UpdateTransferMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delta => "delta",
            Self::Full => "full",
            Self::FallbackFull => "fallback_full",
        }
    }
}

impl UpdateOutcome {
    pub fn format_report(&self, component: &str, json: bool) -> Result<String> {
        if json {
            return serde_json::to_string_pretty(self)
                .context("failed serializing self-update outcome");
        }
        let msg = match self {
            Self::UpToDate {
                current_version,
                latest_version,
            } => format!(
                "{component} {current_version} is already up to date (latest formal release: {latest_version})"
            ),
            Self::Available {
                current_version,
                target_version,
                transfer_mode,
                download_bytes,
                full_bytes,
            } => format!(
                "{component} formal update available: {current_version} -> {target_version} (mode: {}, transfer: {} bytes, full: {} bytes)",
                transfer_mode.as_str(),
                download_bytes,
                full_bytes
            ),
            Self::Updated {
                from_version,
                to_version,
                transfer_mode,
                downloaded_bytes,
                binary_path,
                backup_path,
                restarted_unit,
            } => {
                let restart_note = restarted_unit
                    .as_deref()
                    .map(|u| format!(", restarted {u}"))
                    .unwrap_or_default();
                format!(
                    "{component} updated {from_version} -> {to_version} via {} ({} bytes) at {} (backup: {}{restart_note})",
                    transfer_mode.as_str(),
                    downloaded_bytes,
                    binary_path.display(),
                    backup_path.display()
                )
            }
            Self::RolledBack {
                restored_version,
                binary_path,
                restarted_unit,
            } => {
                let restart_note = restarted_unit
                    .as_deref()
                    .map(|u| format!(", restarted {u}"))
                    .unwrap_or_default();
                format!(
                    "{component} rolled back to {restored_version} at {}{restart_note}",
                    binary_path.display()
                )
            }
        };
        Ok(msg)
    }
}

pub fn current_platform() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("linux-x86_64"),
        ("linux", "aarch64") => Ok("linux-aarch64"),
        ("macos", "aarch64") => Ok("darwin-aarch64"),
        ("macos", "x86_64") => Ok("darwin-x86_64"),
        (os, arch) => bail!("unsupported self-update platform '{os}-{arch}'"),
    }
}

pub fn full_asset_name(component: &str, platform: &str) -> String {
    format!("{component}-{platform}")
}

pub fn delta_asset_name(component: &str, platform: &str) -> String {
    format!("{component}-{platform}.delta")
}

/// Parses a formal semantic version (`1.1.0` or `v1.1.0`), rejecting pre-release tags
/// (such as `1.2.0-rc.1` or `0.4.0-legacy`) so formal deployments never track test builds.
pub fn parse_formal_semver(raw: &str) -> Result<Version> {
    let trimmed = raw.trim();
    let clean = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let ver = Version::parse(clean).with_context(|| format!("invalid semver '{raw}'"))?;
    if !ver.pre.is_empty() {
        bail!("pre-release version '{raw}' is excluded from formal release updates");
    }
    Ok(ver)
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    hex_lower(digest.as_ref())
}

pub fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let mut file = File::open(path)
        .with_context(|| format!("failed to open {} for sha256", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; IO_BUF_BYTES];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("failed reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    let digest = hasher.finalize();
    Ok((hex_lower(digest.as_ref()), total))
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_repo_slug(repo: &str) -> Result<&str> {
    let Some((owner, name)) = repo.split_once('/') else {
        bail!("invalid GitHub repository '{repo}'; expected 'owner/name'");
    };
    let valid_part = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && !p.contains('/')
            && p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !valid_part(owner) || !valid_part(name) {
        bail!("invalid characters in GitHub repository '{repo}'");
    }
    Ok(repo)
}

fn validate_download_url(url: &str) -> Result<()> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if url.starts_with("http://127.0.0.1:")
        || url.starts_with("http://127.0.0.1/")
        || url.starts_with("http://localhost:")
        || url.starts_with("http://localhost/")
        || url.starts_with("http://[::1]:")
    {
        return Ok(());
    }
    bail!("refusing non-HTTPS update URL '{url}'")
}

struct BoundedHashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
    written: u64,
    max_bytes: u64,
}

impl<W: Write> BoundedHashingWriter<W> {
    fn new(inner: W, max_bytes: u64) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            written: 0,
            max_bytes,
        }
    }

    fn finish(mut self) -> std::io::Result<(W, String, u64)> {
        self.inner.flush()?;
        let digest = self.hasher.finalize();
        Ok((self.inner, hex_lower(digest.as_ref()), self.written))
    }
}

impl<W: Write> Write for BoundedHashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let next = self.written.saturating_add(buf.len() as u64);
        if next > self.max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("stream exceeded safety limit of {} bytes", self.max_bytes),
            ));
        }
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.written = self.written.saturating_add(n as u64);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn create_staging_file(path: &Path) -> Result<File> {
    let _ = std::fs::remove_file(path);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("failed to create staging file {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o700));
    }
    Ok(file)
}

fn set_executable_permissions(staged_path: &Path, reference_bin: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(reference_bin)
            .map(|m| m.permissions().mode() | 0o755)
            .unwrap_or(0o755);
        std::fs::set_permissions(staged_path, std::fs::Permissions::from_mode(mode))
            .with_context(|| format!("failed to chmod {}", staged_path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (staged_path, reference_bin);
    }
    Ok(())
}

/// Applies a `qbsdiff` (bsdiff 4.0) binary delta patch onto `source_bytes`, streaming output
/// directly to `dest_path` with bounded 64 KiB buffers and verifying exact size + SHA-256.
pub fn apply_delta_patch_to_file(
    source_bytes: &[u8],
    patch_bytes: &[u8],
    dest_path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<()> {
    if expected_size == 0 || expected_size > MAX_BINARY_BYTES {
        bail!("invalid target binary size {expected_size}");
    }
    if !is_valid_sha256_hex(expected_sha256) {
        bail!("invalid expected target sha256 '{expected_sha256}'");
    }

    let patcher = Bspatch::new(patch_bytes)
        .context("failed to parse bsdiff40 patch header")?
        .buffer_size(IO_BUF_BYTES)
        .delta_min(DELTA_MIN_BYTES);

    let hinted = patcher.hint_target_size();
    if hinted != expected_size {
        bail!("delta patch target size mismatch: header={hinted}, manifest={expected_size}");
    }

    let raw_file = create_staging_file(dest_path)?;
    let mut writer = BoundedHashingWriter::new(
        BufWriter::with_capacity(IO_BUF_BYTES, raw_file),
        expected_size,
    );
    if let Err(err) = patcher.apply(source_bytes, &mut writer) {
        let _ = std::fs::remove_file(dest_path);
        return Err(err).context("failed applying bsdiff40 delta patch");
    }
    let (buf_writer, actual_sha256, written) = match writer.finish() {
        Ok(done) => done,
        Err(err) => {
            let _ = std::fs::remove_file(dest_path);
            return Err(err).context("failed flushing patched binary");
        }
    };
    let file = buf_writer
        .into_inner()
        .map_err(|e| e.into_error())
        .context("failed unwrapping patched file writer")?;
    file.sync_all()
        .with_context(|| format!("failed fsync on {}", dest_path.display()))?;

    if written != expected_size {
        let _ = std::fs::remove_file(dest_path);
        bail!("patched binary size mismatch: expected {expected_size}, got {written}");
    }
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        let _ = std::fs::remove_file(dest_path);
        bail!("patched binary sha256 mismatch: expected {expected_sha256}, got {actual_sha256}");
    }
    Ok(())
}

#[cfg(feature = "release-pack")]
pub fn create_delta_patch(old_bytes: &[u8], new_bytes: &[u8]) -> Result<Vec<u8>> {
    let mut patch = Vec::new();
    Bsdiff::new(old_bytes, new_bytes)
        .compare(std::io::Cursor::new(&mut patch))
        .context("failed generating bsdiff40 delta patch")?;
    Ok(patch)
}

#[cfg(feature = "release-pack")]
#[derive(Debug, Clone)]
pub struct ReleasePackInput {
    pub version: String,
    pub tag: String,
    pub platform: String,
    pub components: Vec<(String, PathBuf, Option<PathBuf>)>,
    pub prev_version: Option<String>,
    pub out_dir: PathBuf,
}

#[cfg(feature = "release-pack")]
pub fn pack_release_bundle(input: &ReleasePackInput) -> Result<ReleaseManifest> {
    let target_ver = parse_formal_semver(&input.version)?;
    let prev_ver = match input.prev_version.as_deref().map(str::trim) {
        Some(v) if !v.is_empty() => {
            let parsed = parse_formal_semver(v)?;
            if parsed >= target_ver {
                bail!("previous formal version {parsed} must be strictly older than {target_ver}");
            }
            Some(parsed)
        }
        _ => None,
    };

    std::fs::create_dir_all(&input.out_dir)
        .with_context(|| format!("failed to create {}", input.out_dir.display()))?;

    let mut artifacts = Vec::new();
    let mut deltas = Vec::new();
    let mut checksum_rows: Vec<(String, String)> = Vec::new();

    for (component, new_bin_path, prev_bin_path) in &input.components {
        let asset_name = full_asset_name(component, &input.platform);
        let out_bin = input.out_dir.join(&asset_name);
        std::fs::copy(new_bin_path, &out_bin).with_context(|| {
            format!(
                "failed copying {} to {}",
                new_bin_path.display(),
                out_bin.display()
            )
        })?;
        set_executable_permissions(&out_bin, new_bin_path)?;
        let (to_sha256, to_size) = sha256_file(&out_bin)?;

        artifacts.push(ReleaseArtifact {
            component: component.clone(),
            platform: input.platform.clone(),
            asset_name: asset_name.clone(),
            size: to_size,
            sha256: to_sha256.clone(),
        });
        checksum_rows.push((to_sha256.clone(), asset_name));

        if let (Some(prev_v), Some(prev_path)) = (&prev_ver, prev_bin_path.as_ref())
            && prev_path.exists()
        {
            let old_bytes = std::fs::read(prev_path).with_context(|| {
                format!("failed reading previous binary {}", prev_path.display())
            })?;
            let new_bytes = std::fs::read(&out_bin)
                .with_context(|| format!("failed reading target binary {}", out_bin.display()))?;
            let from_sha256 = sha256_bytes(&old_bytes);

            if from_sha256 != to_sha256 {
                let patch_bytes = create_delta_patch(&old_bytes, &new_bytes)?;
                let patch_sha256 = sha256_bytes(&patch_bytes);
                let patch_size = patch_bytes.len() as u64;
                let d_asset = delta_asset_name(component, &input.platform);
                let d_path = input.out_dir.join(&d_asset);
                std::fs::write(&d_path, &patch_bytes)
                    .with_context(|| format!("failed writing delta {}", d_path.display()))?;

                // Roundtrip self-verification before publishing delta patch
                let verify_tmp = input.out_dir.join(format!(".verify-{d_asset}.tmp"));
                apply_delta_patch_to_file(
                    &old_bytes,
                    &patch_bytes,
                    &verify_tmp,
                    to_size,
                    &to_sha256,
                )
                .with_context(|| format!("delta roundtrip verification failed for {d_asset}"))?;
                let _ = std::fs::remove_file(&verify_tmp);

                deltas.push(ReleaseDelta {
                    component: component.clone(),
                    platform: input.platform.clone(),
                    asset_name: d_asset.clone(),
                    from_version: prev_v.to_string(),
                    from_sha256,
                    patch_size,
                    patch_sha256: patch_sha256.clone(),
                    to_size,
                    to_sha256,
                });
                checksum_rows.push((patch_sha256, d_asset));
            }
        }
    }

    let manifest = ReleaseManifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        version: target_ver.to_string(),
        tag: input.tag.clone(),
        published_at: Utc::now(),
        artifacts,
        deltas,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    let manifest_sha256 = sha256_bytes(&manifest_bytes);
    let manifest_path = input.out_dir.join(MANIFEST_ASSET_NAME);
    std::fs::write(&manifest_path, &manifest_bytes)
        .with_context(|| format!("failed writing {}", manifest_path.display()))?;
    checksum_rows.push((manifest_sha256, MANIFEST_ASSET_NAME.to_string()));

    let mut sums = String::new();
    for (hash, name) in &checksum_rows {
        sums.push_str(hash);
        sums.push_str("  ");
        sums.push_str(name);
        sums.push('\n');
    }
    let sums_path = input.out_dir.join(SHA256SUMS_ASSET_NAME);
    std::fs::write(&sums_path, sums)
        .with_context(|| format!("failed writing {}", sums_path.display()))?;

    Ok(manifest)
}

fn build_http_client(component: &str, version: &str) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(format!("{component}/{version}"))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()
        .context("failed to build self-update HTTP client")
}

async fn select_formal_release(
    client: &reqwest::Client,
    api_base: &str,
    repo: &str,
    target_version: Option<&str>,
    github_token: Option<&str>,
) -> Result<(GithubRelease, Version)> {
    validate_repo_slug(repo)?;
    let base = api_base.trim_end_matches('/');
    let url = format!("{base}/repos/{repo}/releases?per_page=30");
    validate_download_url(&url)?;

    let mut req = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(tok) = github_token.map(str::trim).filter(|t| !t.is_empty()) {
        req = req.bearer_auth(tok);
    }

    let resp = req
        .send()
        .await
        .with_context(|| format!("failed querying GitHub releases at {url}"))?
        .error_for_status()
        .with_context(|| format!("GitHub releases endpoint returned error at {url}"))?;

    let releases: Vec<GithubRelease> = resp
        .json()
        .await
        .context("failed parsing GitHub releases JSON")?;

    let mut formal: Vec<(GithubRelease, Version)> = Vec::new();
    for rel in releases {
        if rel.draft || rel.prerelease {
            continue;
        }
        if let Ok(ver) = parse_formal_semver(&rel.tag_name) {
            formal.push((rel, ver));
        }
    }

    if let Some(wanted_raw) = target_version.map(str::trim).filter(|s| !s.is_empty()) {
        let wanted = parse_formal_semver(wanted_raw)?;
        formal
            .into_iter()
            .find(|(_, v)| v == &wanted)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "formal release '{wanted}' not found in {repo} (drafts and pre-releases are excluded)"
                )
            })
    } else {
        formal
            .into_iter()
            .max_by(|(_, a), (_, b)| a.cmp(b))
            .ok_or_else(|| anyhow::anyhow!("no formal GitHub releases found in {repo}"))
    }
}

async fn download_bytes_bounded(
    client: &reqwest::Client,
    url: &str,
    max_bytes: u64,
    expected_sha256: Option<&str>,
) -> Result<Vec<u8>> {
    validate_download_url(url)?;
    if let Some(exp) = expected_sha256
        && !is_valid_sha256_hex(exp)
    {
        bail!("invalid expected sha256 '{exp}'");
    }

    let mut resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed requesting {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error downloading {url}"))?;

    let cap = resp
        .content_length()
        .map(|len| len.min(max_bytes) as usize)
        .unwrap_or(4096)
        .min(IO_BUF_BYTES);
    let mut writer = BoundedHashingWriter::new(Vec::with_capacity(cap), max_bytes);

    while let Some(chunk) = resp
        .chunk()
        .await
        .with_context(|| format!("failed reading response stream from {url}"))?
    {
        writer
            .write_all(&chunk)
            .with_context(|| format!("download from {url} exceeded limit"))?;
    }

    let (bytes, actual_sha256, _) = writer.finish().context("failed finalizing download hash")?;
    if let Some(exp) = expected_sha256
        && !actual_sha256.eq_ignore_ascii_case(exp)
    {
        bail!("sha256 mismatch for {url}: expected {exp}, got {actual_sha256}");
    }
    Ok(bytes)
}

async fn download_to_file_verified(
    client: &reqwest::Client,
    url: &str,
    dest_path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<()> {
    validate_download_url(url)?;
    if expected_size == 0 || expected_size > MAX_BINARY_BYTES {
        bail!("invalid expected binary size {expected_size}");
    }
    if !is_valid_sha256_hex(expected_sha256) {
        bail!("invalid expected sha256 '{expected_sha256}'");
    }

    let mut resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed requesting binary {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error downloading binary {url}"))?;

    let raw_file = create_staging_file(dest_path)?;
    let mut writer = BoundedHashingWriter::new(
        BufWriter::with_capacity(IO_BUF_BYTES, raw_file),
        expected_size,
    );

    while let Some(chunk) = resp
        .chunk()
        .await
        .with_context(|| format!("failed reading binary stream from {url}"))?
    {
        if let Err(err) = writer.write_all(&chunk) {
            let _ = std::fs::remove_file(dest_path);
            return Err(err)
                .with_context(|| format!("binary stream from {url} exceeded expected size"));
        }
    }

    let (buf_writer, actual_sha256, written) = match writer.finish() {
        Ok(done) => done,
        Err(err) => {
            let _ = std::fs::remove_file(dest_path);
            return Err(err).context("failed flushing downloaded binary");
        }
    };
    let file = buf_writer
        .into_inner()
        .map_err(|e| e.into_error())
        .context("failed unwrapping downloaded file writer")?;
    file.sync_all()
        .with_context(|| format!("failed fsync on {}", dest_path.display()))?;

    if written != expected_size {
        let _ = std::fs::remove_file(dest_path);
        bail!("downloaded binary size mismatch: expected {expected_size}, got {written}");
    }
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        let _ = std::fs::remove_file(dest_path);
        bail!("downloaded binary sha256 mismatch: expected {expected_sha256}, got {actual_sha256}");
    }
    Ok(())
}

fn resolve_target_bin_path(explicit: Option<&Path>) -> Result<PathBuf> {
    let raw = match explicit {
        Some(p) => p.to_path_buf(),
        None => std::env::current_exe().context("failed resolving current executable path")?,
    };
    if raw.is_absolute() {
        Ok(raw)
    } else {
        Ok(std::env::current_dir()
            .context("failed resolving current working directory")?
            .join(raw))
    }
}

pub fn backup_path_for(bin_path: &Path) -> Result<PathBuf> {
    let parent = bin_path.parent().ok_or_else(|| {
        anyhow::anyhow!(
            "binary path '{}' has no parent directory",
            bin_path.display()
        )
    })?;
    let name = bin_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| {
            anyhow::anyhow!("binary path '{}' has invalid filename", bin_path.display())
        })?;
    Ok(parent.join(format!("{name}.bak")))
}

fn staging_path_for(bin_path: &Path, suffix: &str) -> Result<PathBuf> {
    let parent = bin_path.parent().ok_or_else(|| {
        anyhow::anyhow!(
            "binary path '{}' has no parent directory",
            bin_path.display()
        )
    })?;
    let name = bin_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| {
            anyhow::anyhow!("binary path '{}' has invalid filename", bin_path.display())
        })?;
    Ok(parent.join(format!(".{name}.{suffix}.{}", std::process::id())))
}

async fn verify_binary_version(
    bin_path: &Path,
    expected_component: &str,
    expected_ver: Option<&Version>,
) -> Result<Version> {
    let prog = bin_path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non-UTF-8 binary path '{}'", bin_path.display()))?;
    let out = run_cmd(prog, &["--version"], None, 5)
        .await
        .with_context(|| {
            format!(
                "failed executing '{} --version' self-test",
                bin_path.display()
            )
        })?;
    if out.status_code != 0 {
        bail!(
            "'{} --version' failed with exit {}: {}",
            bin_path.display(),
            out.status_code,
            out.stderr.trim()
        );
    }
    let first_line = out.stdout.lines().next().unwrap_or("").trim();
    let mut parts = first_line.split_whitespace();
    let reported_name = parts.next().unwrap_or("");
    let reported_ver_raw = parts.next().unwrap_or("");
    if reported_name != expected_component {
        bail!(
            "binary self-test component mismatch: expected '{expected_component}', got '{first_line}'"
        );
    }
    let reported_ver = parse_formal_semver(reported_ver_raw)
        .with_context(|| format!("unexpected version output '{first_line}'"))?;
    if let Some(exp) = expected_ver
        && &reported_ver != exp
    {
        bail!("binary self-test version mismatch: expected {exp}, got {reported_ver}");
    }
    Ok(reported_ver)
}

fn detect_xdg_runtime_dir() -> Option<String> {
    if let Ok(val) = std::env::var("XDG_RUNTIME_DIR")
        && !val.trim().is_empty()
    {
        return None;
    }
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let uid = rest.split_whitespace().next()?;
            let candidate = format!("/run/user/{uid}");
            if Path::new(&candidate).is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

async fn restart_systemd_unit(spec: &ServiceRestartSpec) -> Result<()> {
    if !is_valid_unit_name(&spec.unit) {
        bail!("invalid systemd unit name '{}'", spec.unit);
    }
    let mut env_map = HashMap::new();
    let envs = if spec.user_scope {
        if let Some(xdg) = detect_xdg_runtime_dir() {
            let bus = format!("{xdg}/bus");
            if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() && Path::new(&bus).exists() {
                env_map.insert(
                    "DBUS_SESSION_BUS_ADDRESS".to_string(),
                    format!("unix:path={bus}"),
                );
            }
            env_map.insert("XDG_RUNTIME_DIR".to_string(), xdg);
        }
        (!env_map.is_empty()).then_some(&env_map)
    } else {
        None
    };

    let out = if spec.user_scope {
        run_cmd("systemctl", &["--user", "restart", &spec.unit], envs, 30).await?
    } else {
        run_cmd("systemctl", &["restart", &spec.unit], None, 30).await?
    };

    if out.status_code != 0 {
        bail!(
            "systemctl restart {} failed (exit {}): {}",
            spec.unit,
            out.status_code,
            out.stderr.trim()
        );
    }
    Ok(())
}

fn write_atomic_copy_or_link(src: &Path, dst: &Path) -> Result<()> {
    let tmp = staging_path_for(dst, "linktmp")?;
    let _ = std::fs::remove_file(&tmp);
    if std::fs::hard_link(src, &tmp).is_err() {
        std::fs::copy(src, &tmp)
            .with_context(|| format!("failed copying {} to {}", src.display(), tmp.display()))?;
        set_executable_permissions(&tmp, src)?;
    }
    if let Err(err) = std::fs::rename(&tmp, dst) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err)
            .with_context(|| format!("failed renaming {} to {}", tmp.display(), dst.display()));
    }
    Ok(())
}

async fn rollback_from_backup(
    bin_path: &Path,
    component: &str,
    restart_service: Option<&ServiceRestartSpec>,
) -> Result<UpdateOutcome> {
    let bak_path = backup_path_for(bin_path)?;
    if !bak_path.exists() {
        bail!("backup binary '{}' does not exist", bak_path.display());
    }
    let restored_ver = verify_binary_version(&bak_path, component, None).await?;
    write_atomic_copy_or_link(&bak_path, bin_path)?;
    verify_binary_version(bin_path, component, Some(&restored_ver)).await?;

    let restarted_unit = if let Some(svc) = restart_service {
        restart_systemd_unit(svc).await?;
        Some(svc.unit.clone())
    } else {
        None
    };

    Ok(UpdateOutcome::RolledBack {
        restored_version: restored_ver.to_string(),
        binary_path: bin_path.to_path_buf(),
        restarted_unit,
    })
}

async fn try_stage_via_delta(
    client: &reqwest::Client,
    bin_path: &Path,
    delta: &ReleaseDelta,
    delta_url: &str,
    staged_path: &Path,
    artifact: &ReleaseArtifact,
) -> Result<u64> {
    let patch_bytes = download_bytes_bounded(
        client,
        delta_url,
        delta.patch_size,
        Some(&delta.patch_sha256),
    )
    .await?;
    if patch_bytes.len() as u64 != delta.patch_size {
        bail!(
            "delta patch size mismatch: expected {}, got {}",
            delta.patch_size,
            patch_bytes.len()
        );
    }
    let source_bytes = std::fs::read(bin_path)
        .with_context(|| format!("failed reading current binary {}", bin_path.display()))?;
    apply_delta_patch_to_file(
        &source_bytes,
        &patch_bytes,
        staged_path,
        artifact.size,
        &artifact.sha256,
    )?;
    Ok(delta.patch_size)
}

pub async fn run_self_update(req: &SelfUpdateRequest) -> Result<UpdateOutcome> {
    let bin_path = resolve_target_bin_path(req.bin_path.as_deref())?;
    if !bin_path.exists() {
        bail!("target binary '{}' does not exist", bin_path.display());
    }

    if req.rollback {
        return rollback_from_backup(&bin_path, &req.component, req.restart_service.as_ref()).await;
    }

    let current_ver = if req.bin_path.is_some() {
        match verify_binary_version(&bin_path, &req.component, None).await {
            Ok(ver) => ver,
            Err(_) => parse_formal_semver(&req.current_version)?,
        }
    } else {
        parse_formal_semver(&req.current_version)?
    };
    let current_ver_str = current_ver.to_string();
    let client = build_http_client(&req.component, &current_ver_str)?;
    let (release, target_ver) = select_formal_release(
        &client,
        &req.api_base,
        &req.repo,
        req.target_version.as_deref(),
        req.github_token.as_deref(),
    )
    .await?;

    if target_ver < current_ver {
        if req.target_version.is_some() {
            bail!(
                "refusing downgrade from {current_ver} to {target_ver}; use --rollback to restore previous backup"
            );
        }
        return Ok(UpdateOutcome::UpToDate {
            current_version: current_ver.to_string(),
            latest_version: target_ver.to_string(),
        });
    }
    if target_ver == current_ver {
        return Ok(UpdateOutcome::UpToDate {
            current_version: current_ver.to_string(),
            latest_version: target_ver.to_string(),
        });
    }

    let manifest_asset = release
        .assets
        .iter()
        .find(|a| a.name == MANIFEST_ASSET_NAME)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "formal release '{}' is missing required {}",
                release.tag_name,
                MANIFEST_ASSET_NAME
            )
        })?;
    let manifest_bytes = download_bytes_bounded(
        &client,
        &manifest_asset.browser_download_url,
        MAX_MANIFEST_BYTES,
        None,
    )
    .await?;
    let manifest: ReleaseManifest =
        serde_json::from_slice(&manifest_bytes).context("failed parsing release-manifest.json")?;
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        bail!(
            "unsupported release-manifest schema_version {} (expected {})",
            manifest.schema_version,
            MANIFEST_SCHEMA_VERSION
        );
    }
    let manifest_ver = parse_formal_semver(&manifest.version)?;
    if manifest_ver != target_ver {
        bail!(
            "release-manifest version mismatch: tag={} vs manifest={}",
            target_ver,
            manifest_ver
        );
    }

    let platform = current_platform()?;
    let artifact = manifest
        .artifacts
        .iter()
        .find(|a| a.component == req.component && a.platform == platform)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no release artifact for component '{}' on platform '{}'",
                req.component,
                platform
            )
        })?;
    if artifact.size == 0 || artifact.size > MAX_BINARY_BYTES {
        bail!("invalid artifact size {} in manifest", artifact.size);
    }
    if !is_valid_sha256_hex(&artifact.sha256) {
        bail!("invalid artifact sha256 '{}' in manifest", artifact.sha256);
    }

    let (current_sha256, _) = sha256_file(&bin_path)?;
    if current_sha256.eq_ignore_ascii_case(&artifact.sha256) {
        return Ok(UpdateOutcome::UpToDate {
            current_version: current_ver.to_string(),
            latest_version: target_ver.to_string(),
        });
    }

    let matching_delta = manifest
        .deltas
        .iter()
        .find(|d| {
            d.component == req.component
                && d.platform == platform
                && parse_formal_semver(&d.from_version).ok().as_ref() == Some(&current_ver)
                && d.from_sha256.eq_ignore_ascii_case(&current_sha256)
                && d.to_sha256.eq_ignore_ascii_case(&artifact.sha256)
                && d.to_size == artifact.size
                && d.patch_size > 0
                && d.patch_size <= MAX_BINARY_BYTES
                && is_valid_sha256_hex(&d.patch_sha256)
        })
        .and_then(|d| {
            release
                .assets
                .iter()
                .find(|a| a.name == d.asset_name)
                .map(|a| (d, a))
        });

    if req.check_only {
        return match matching_delta {
            Some((d, _)) => Ok(UpdateOutcome::Available {
                current_version: current_ver.to_string(),
                target_version: target_ver.to_string(),
                transfer_mode: UpdateTransferMode::Delta,
                download_bytes: d.patch_size,
                full_bytes: artifact.size,
            }),
            None => Ok(UpdateOutcome::Available {
                current_version: current_ver.to_string(),
                target_version: target_ver.to_string(),
                transfer_mode: UpdateTransferMode::Full,
                download_bytes: artifact.size,
                full_bytes: artifact.size,
            }),
        };
    }

    let staged_path = staging_path_for(&bin_path, "stage")?;
    let (transfer_mode, downloaded_bytes) = if let Some((delta, delta_asset)) = matching_delta {
        info!(
            component = %req.component,
            from = %current_ver,
            to = %target_ver,
            patch_bytes = delta.patch_size,
            full_bytes = artifact.size,
            "attempting incremental binary delta update"
        );
        match try_stage_via_delta(
            &client,
            &bin_path,
            delta,
            &delta_asset.browser_download_url,
            &staged_path,
            artifact,
        )
        .await
        {
            Ok(bytes) => (UpdateTransferMode::Delta, bytes),
            Err(err) => {
                let _ = std::fs::remove_file(&staged_path);
                warn!(
                    error = %err,
                    component = %req.component,
                    from = %current_ver,
                    to = %target_ver,
                    "incremental delta update failed; falling back to full formal release binary"
                );
                let full_asset = release
                    .assets
                    .iter()
                    .find(|a| a.name == artifact.asset_name)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "missing full binary asset '{}' on release '{}'",
                            artifact.asset_name,
                            release.tag_name
                        )
                    })?;
                download_to_file_verified(
                    &client,
                    &full_asset.browser_download_url,
                    &staged_path,
                    artifact.size,
                    &artifact.sha256,
                )
                .await?;
                (UpdateTransferMode::FallbackFull, artifact.size)
            }
        }
    } else {
        info!(
            component = %req.component,
            from = %current_ver,
            to = %target_ver,
            full_bytes = artifact.size,
            "downloading full formal release binary"
        );
        let full_asset = release
            .assets
            .iter()
            .find(|a| a.name == artifact.asset_name)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "missing full binary asset '{}' on release '{}'",
                    artifact.asset_name,
                    release.tag_name
                )
            })?;
        download_to_file_verified(
            &client,
            &full_asset.browser_download_url,
            &staged_path,
            artifact.size,
            &artifact.sha256,
        )
        .await?;
        (UpdateTransferMode::Full, artifact.size)
    };

    if let Err(err) = set_executable_permissions(&staged_path, &bin_path) {
        let _ = std::fs::remove_file(&staged_path);
        return Err(err);
    }
    if let Err(err) = verify_binary_version(&staged_path, &req.component, Some(&target_ver)).await {
        let _ = std::fs::remove_file(&staged_path);
        return Err(err.context("staged binary failed pre-swap --version check"));
    }

    let bak_path = backup_path_for(&bin_path)?;
    write_atomic_copy_or_link(&bin_path, &bak_path)
        .context("failed creating pre-update .bak backup")?;

    if let Err(err) = std::fs::rename(&staged_path, &bin_path) {
        let _ = std::fs::remove_file(&staged_path);
        return Err(err).with_context(|| format!("failed atomic swap onto {}", bin_path.display()));
    }

    let activation: Result<Option<String>> = async {
        verify_binary_version(&bin_path, &req.component, Some(&target_ver)).await?;
        if let Some(svc) = req.restart_service.as_ref() {
            restart_systemd_unit(svc).await?;
            Ok(Some(svc.unit.clone()))
        } else {
            Ok(None)
        }
    }
    .await;

    match activation {
        Ok(restarted_unit) => Ok(UpdateOutcome::Updated {
            from_version: current_ver.to_string(),
            to_version: target_ver.to_string(),
            transfer_mode,
            downloaded_bytes,
            binary_path: bin_path,
            backup_path: bak_path,
            restarted_unit,
        }),
        Err(activate_err) => {
            warn!(
                error = %activate_err,
                backup = %bak_path.display(),
                "post-swap activation failed; automatically rolling back from backup"
            );
            let _ = write_atomic_copy_or_link(&bak_path, &bin_path);
            if let Some(svc) = req.restart_service.as_ref() {
                let _ = restart_systemd_unit(svc).await;
            }
            bail!(
                "update to {target_ver} failed post-swap activation and was automatically rolled back: {activate_err:#}"
            );
        }
    }
}

#[cfg(all(test, feature = "release-pack"))]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, State};
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::{Json, Router};
    use std::sync::{Arc, Mutex};

    fn make_mock_binary(dir: &Path, name: &str, component: &str, ver: &str, salt: &str) -> PathBuf {
        let path = dir.join(name);
        let mut script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"{component} {ver}\"\n  exit 0\nfi\n"
        );
        for i in 0..1500 {
            script.push_str(&format!(
                "# shared-segment-{i:04}-ops-console-telemetry-block\n"
            ));
        }
        script.push_str(&format!("# release-build-salt-{salt}\n"));
        std::fs::write(&path, script.as_bytes()).expect("write mock binary");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("chmod mock binary");
        }
        path
    }

    #[test]
    fn formal_semver_rejects_prerelease_and_accepts_release_tags() {
        assert_eq!(
            parse_formal_semver("v1.1.0").expect("v1.1.0"),
            Version::new(1, 1, 0)
        );
        assert_eq!(
            parse_formal_semver("1.0.0").expect("1.0.0"),
            Version::new(1, 0, 0)
        );
        assert!(parse_formal_semver("v0.4.0-legacy").is_err());
        assert!(parse_formal_semver("v1.2.0-rc.1").is_err());
        assert!(parse_formal_semver("2.0.0-beta.2").is_err());
        assert!(parse_formal_semver("not-a-semver").is_err());
    }

    #[test]
    fn url_and_repo_validation_blocks_insecure_inputs() {
        assert!(validate_repo_slug("veritaswiki/ops-console").is_ok());
        assert!(validate_repo_slug("../evil").is_err());
        assert!(validate_repo_slug("a/b/c").is_err());
        assert!(validate_download_url("https://github.com/veritaswiki/ops-console").is_ok());
        assert!(validate_download_url("http://127.0.0.1:8080/test").is_ok());
        assert!(validate_download_url("http://example.com/evil").is_err());
    }

    #[derive(Default)]
    struct MockReleaseState {
        releases_json: serde_json::Value,
        assets: HashMap<String, Vec<u8>>,
        hits: HashMap<String, usize>,
    }

    async fn handle_releases(
        State(state): State<Arc<Mutex<MockReleaseState>>>,
    ) -> impl IntoResponse {
        let mut guard = state.lock().expect("lock state");
        *guard.hits.entry("releases_api".to_string()).or_insert(0) += 1;
        Json(guard.releases_json.clone())
    }

    async fn handle_asset(
        AxumPath(name): AxumPath<String>,
        State(state): State<Arc<Mutex<MockReleaseState>>>,
    ) -> impl IntoResponse {
        let mut guard = state.lock().expect("lock state");
        *guard.hits.entry(name.clone()).or_insert(0) += 1;
        match guard.assets.get(&name).cloned() {
            Some(bytes) => (StatusCode::OK, bytes).into_response(),
            None => (StatusCode::NOT_FOUND, "missing").into_response(),
        }
    }

    #[tokio::test]
    async fn self_update_e2e_formal_filter_delta_fallback_and_rollback() {
        let tmp = std::env::temp_dir().join(format!("ops-update-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("create temp dir");

        let platform = current_platform().expect("supported test platform");
        let v100_src = make_mock_binary(&tmp, "src-probe-1.0.0", "ops-probe", "1.0.0", "v100");
        let v110_src = make_mock_binary(&tmp, "src-probe-1.1.0", "ops-probe", "1.1.0", "v110");
        let dist_dir = tmp.join("dist");

        let manifest = pack_release_bundle(&ReleasePackInput {
            version: "1.1.0".to_string(),
            tag: "v1.1.0".to_string(),
            platform: platform.to_string(),
            components: vec![(
                "ops-probe".to_string(),
                v110_src.clone(),
                Some(v100_src.clone()),
            )],
            prev_version: Some("1.0.0".to_string()),
            out_dir: dist_dir.clone(),
        })
        .expect("pack release bundle");

        assert_eq!(manifest.artifacts.len(), 1);
        assert_eq!(manifest.deltas.len(), 1);
        let delta_meta = &manifest.deltas[0];
        let full_meta = &manifest.artifacts[0];
        assert!(
            delta_meta.patch_size < full_meta.size / 10,
            "expected delta ({}) << full ({})",
            delta_meta.patch_size,
            full_meta.size
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("local addr");
        let base_url = format!("http://{addr}");

        let mut assets = HashMap::new();
        for entry in std::fs::read_dir(&dist_dir).expect("read dist") {
            let entry = entry.expect("dir entry");
            let fname = entry.file_name().to_string_lossy().to_string();
            assets.insert(fname, std::fs::read(entry.path()).expect("read asset"));
        }

        let releases_json = serde_json::json!([
            {
                "tag_name": "v9.9.9",
                "draft": true,
                "prerelease": false,
                "assets": []
            },
            {
                "tag_name": "v8.8.8",
                "draft": false,
                "prerelease": true,
                "assets": []
            },
            {
                "tag_name": "v7.7.7-rc.1",
                "draft": false,
                "prerelease": false,
                "assets": []
            },
            {
                "tag_name": "v1.1.0",
                "draft": false,
                "prerelease": false,
                "assets": [
                    {
                        "name": MANIFEST_ASSET_NAME,
                        "browser_download_url": format!("{base_url}/assets/{MANIFEST_ASSET_NAME}")
                    },
                    {
                        "name": full_meta.asset_name,
                        "browser_download_url": format!("{base_url}/assets/{}", full_meta.asset_name)
                    },
                    {
                        "name": delta_meta.asset_name,
                        "browser_download_url": format!("{base_url}/assets/{}", delta_meta.asset_name)
                    }
                ]
            }
        ]);

        let state = Arc::new(Mutex::new(MockReleaseState {
            releases_json,
            assets,
            hits: HashMap::new(),
        }));
        let app = Router::new()
            .route(
                "/repos/veritaswiki/ops-console/releases",
                get(handle_releases),
            )
            .route("/assets/{name}", get(handle_asset))
            .with_state(Arc::clone(&state));
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let installed_bin = tmp.join("ops-probe");
        std::fs::copy(&v100_src, &installed_bin).expect("install v1.0.0");

        let base_req = SelfUpdateRequest {
            component: "ops-probe".to_string(),
            current_version: "1.0.0".to_string(),
            repo: DEFAULT_GITHUB_REPO.to_string(),
            api_base: base_url.clone(),
            target_version: None,
            check_only: true,
            rollback: false,
            bin_path: Some(installed_bin.clone()),
            restart_service: None,
            github_token: None,
        };

        // 1. Check-only picks formal v1.1.0 (ignoring draft/prerelease/rc) and advertises Delta
        let check_out = run_self_update(&base_req).await.expect("check update");
        assert_eq!(
            check_out,
            UpdateOutcome::Available {
                current_version: "1.0.0".to_string(),
                target_version: "1.1.0".to_string(),
                transfer_mode: UpdateTransferMode::Delta,
                download_bytes: delta_meta.patch_size,
                full_bytes: full_meta.size,
            }
        );

        // 2. Apply incremental delta update 1.0.0 -> 1.1.0 (zero full binary downloads)
        let mut update_req = base_req.clone();
        update_req.check_only = false;
        let upd_out = run_self_update(&update_req)
            .await
            .expect("apply delta update");
        let bak_path = backup_path_for(&installed_bin).expect("bak path");
        assert_eq!(
            upd_out,
            UpdateOutcome::Updated {
                from_version: "1.0.0".to_string(),
                to_version: "1.1.0".to_string(),
                transfer_mode: UpdateTransferMode::Delta,
                downloaded_bytes: delta_meta.patch_size,
                binary_path: installed_bin.clone(),
                backup_path: bak_path.clone(),
                restarted_unit: None,
            }
        );
        assert_eq!(
            verify_binary_version(&installed_bin, "ops-probe", None)
                .await
                .expect("installed version"),
            Version::new(1, 1, 0)
        );
        assert_eq!(
            verify_binary_version(&bak_path, "ops-probe", None)
                .await
                .expect("bak version"),
            Version::new(1, 0, 0)
        );
        {
            let guard = state.lock().expect("lock");
            assert_eq!(
                guard.hits.get(&full_meta.asset_name).copied().unwrap_or(0),
                0
            );
            assert_eq!(
                guard.hits.get(&delta_meta.asset_name).copied().unwrap_or(0),
                1
            );
        }

        // 3. Running again at 1.1.0 skips immediately with ZERO manifest or binary downloads
        {
            state.lock().expect("lock").hits.clear();
        }
        let mut uptodate_req = update_req.clone();
        uptodate_req.current_version = "1.1.0".to_string();
        let skip_out = run_self_update(&uptodate_req).await.expect("up to date");
        assert_eq!(
            skip_out,
            UpdateOutcome::UpToDate {
                current_version: "1.1.0".to_string(),
                latest_version: "1.1.0".to_string(),
            }
        );
        {
            let guard = state.lock().expect("lock");
            assert_eq!(guard.hits.get("releases_api").copied().unwrap_or(0), 1);
            assert_eq!(guard.hits.get(MANIFEST_ASSET_NAME).copied().unwrap_or(0), 0);
            assert_eq!(
                guard.hits.get(&delta_meta.asset_name).copied().unwrap_or(0),
                0
            );
            assert_eq!(
                guard.hits.get(&full_meta.asset_name).copied().unwrap_or(0),
                0
            );
        }

        // 4. Manual --rollback restores 1.0.0 from .bak
        let mut rb_req = uptodate_req.clone();
        rb_req.rollback = true;
        let rb_out = run_self_update(&rb_req).await.expect("manual rollback");
        assert_eq!(
            rb_out,
            UpdateOutcome::RolledBack {
                restored_version: "1.0.0".to_string(),
                binary_path: installed_bin.clone(),
                restarted_unit: None,
            }
        );
        assert_eq!(
            verify_binary_version(&installed_bin, "ops-probe", None)
                .await
                .expect("restored 1.0.0"),
            Version::new(1, 0, 0)
        );

        // 5. Corrupt delta bytes -> automatic fallback to full binary (FallbackFull)
        {
            let mut guard = state.lock().expect("lock");
            guard.assets.insert(
                delta_meta.asset_name.clone(),
                b"corrupted-delta-payload".to_vec(),
            );
        }
        let fb_out = run_self_update(&update_req)
            .await
            .expect("fallback full update");
        assert_eq!(
            fb_out,
            UpdateOutcome::Updated {
                from_version: "1.0.0".to_string(),
                to_version: "1.1.0".to_string(),
                transfer_mode: UpdateTransferMode::FallbackFull,
                downloaded_bytes: full_meta.size,
                binary_path: installed_bin.clone(),
                backup_path: bak_path.clone(),
                restarted_unit: None,
            }
        );

        // 6. Post-swap activation failure (failing systemd unit restart) auto-rolls back to 1.0.0
        let _ = run_self_update(&rb_req).await.expect("reset to 1.0.0");
        let mut fail_restart_req = update_req.clone();
        fail_restart_req.restart_service = Some(ServiceRestartSpec {
            unit: "ops-nonexistent-unit-for-rollback-test.service".to_string(),
            user_scope: true,
        });
        let err = run_self_update(&fail_restart_req)
            .await
            .expect_err("expected post-swap restart failure");
        assert!(
            format!("{err:#}").contains("automatically rolled back"),
            "unexpected error: {err:#}"
        );
        assert_eq!(
            verify_binary_version(&installed_bin, "ops-probe", None)
                .await
                .expect("auto-rolled-back version"),
            Version::new(1, 0, 0)
        );

        server_task.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn http_client_supports_socks5h_proxy() {
        let proxy = reqwest::Proxy::all("socks5h://100.113.26.120:11080")
            .expect("socks5h proxy scheme should be supported");
        let _client = reqwest::Client::builder()
            .proxy(proxy)
            .build()
            .expect("reqwest::Client with socks5h proxy should build");
    }
}
