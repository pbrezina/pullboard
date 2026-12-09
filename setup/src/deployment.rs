//! Host-only, startup-time deployment protocol v1. Never reads application YAML.
//! The stable update service must finish before the generated application service starts.
use crate::install::{
    Channel, InstallError, MAX_TOOL, Paths, UPDATE_SERVICE, files::DeploymentFiles,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    future::Future,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{io::AsyncReadExt, process::Command};
use tokio_util::sync::CancellationToken;

const REPOSITORY: &str = "ghcr.io/pbrezina/pullboard";
const ASSETS: &str = "/usr/share/pullboard/deployment";
const LIMIT: usize = 1024 * 1024;
const BLOCKED: InstallError =
    InstallError("candidate deployment rejected; inspect prerequisites and update diagnostics");
const CHANGED: InstallError =
    InstallError("managed deployment was customized or changed; preserve it and resolve manually");
const FAILED: InstallError = InstallError("deployment command failed; raw output withheld");
const COSIGN_UNUSABLE: InstallError =
    InstallError("cosign lookup or executable validation failed; check the verifier and PATH");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SignatureVerification {
    Verified,
    CosignUnavailable,
}

impl SignatureVerification {
    fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::CosignUnavailable => "cosign_unavailable",
        }
    }
}

/// Only confirmed absence permits skipping verification. A broken link, denied
/// lookup, non-executable file or later spawn failure must not downgrade trust.
fn find_cosign(search_path: &OsStr) -> Result<Option<PathBuf>, InstallError> {
    for directory in std::env::split_paths(search_path) {
        let directory = if directory.is_absolute() {
            directory
        } else {
            std::env::current_dir()
                .map_err(|_| COSIGN_UNUSABLE)?
                .join(directory)
        };
        let program = directory.join("cosign");
        match std::fs::symlink_metadata(&program) {
            Ok(_) => {
                let metadata = std::fs::metadata(&program).map_err(|_| COSIGN_UNUSABLE)?;
                if !metadata.is_file() || metadata.mode() & 0o111 == 0 {
                    return Err(COSIGN_UNUSABLE);
                }
                return Ok(Some(program));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(COSIGN_UNUSABLE),
        }
    }
    Ok(None)
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn hex_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn pinned(image: &str) -> bool {
    image
        .strip_prefix(&format!("{REPOSITORY}@sha256:"))
        .is_some_and(hex_digest)
}

fn normalize_image_id(image: &str) -> Option<String> {
    // Podman inspect uses a bare hash; also accept the algorithm-prefixed form.
    let digest = image.strip_prefix("sha256:").unwrap_or(image);
    hex_digest(digest).then(|| format!("sha256:{digest}"))
}

pub(crate) fn valid_tool(bytes: &[u8]) -> bool {
    fn word(bytes: &[u8], offset: usize, size: usize) -> Option<u64> {
        let mut value = [0u8; 8];
        value
            .get_mut(..size)?
            .copy_from_slice(bytes.get(offset..offset.checked_add(size)?)?);
        Some(u64::from_le_bytes(value))
    }
    fn inspect(bytes: &[u8]) -> Option<()> {
        if bytes.len() < 64
            || bytes.len() > MAX_TOOL
            || !bytes.starts_with(b"\x7fELF\x02\x01\x01")
            || word(bytes, 18, 2)? != 62
            || ![2, 3].contains(&word(bytes, 16, 2)?)
        {
            return None;
        }
        let start = usize::try_from(word(bytes, 32, 8)?).ok()?;
        let size = usize::try_from(word(bytes, 54, 2)?).ok()?;
        let count = usize::try_from(word(bytes, 56, 2)?).ok()?;
        if size != 56 || count == 0 || count > 256 {
            return None;
        }
        bytes.get(start..start.checked_add(size.checked_mul(count)?)?)?;
        for index in 0..count {
            let header = start + size * index;
            match word(bytes, header, 4)? {
                3 => return None, // PT_INTERP: would require a host dynamic loader.
                2 => {
                    // Static PIE may have relocations, but must not need shared libraries.
                    let offset = usize::try_from(word(bytes, header + 8, 8)?).ok()?;
                    let length = usize::try_from(word(bytes, header + 32, 8)?).ok()?;
                    if length > 65536 || length % 16 != 0 {
                        return None;
                    }
                    let entries = bytes.get(offset..offset.checked_add(length)?)?;
                    for entry in entries.as_chunks::<16>().0 {
                        match word(entry, 0, 8)? {
                            0 => break,
                            1 => return None, // DT_NEEDED.
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Some(())
    }
    inspect(bytes).is_some()
}

pub(crate) fn initial_state(unit: &str, updater: &[u8]) -> Vec<u8> {
    json!({"protocol":1,"unit":unit,"updater_hashes":[hash(updater)],
        "signature_verification":null,
        "service_hash":hash(UPDATE_SERVICE.as_bytes()),
        "helper_hash":hash(include_bytes!("../../scripts/prepare-ca-bundle.sh")),
        "helper_generation":null,
        "bootstrap_helper_hash":hash(include_bytes!("../../scripts/prepare-ca-bundle.sh"))})
    .to_string()
    .into_bytes()
}

pub(crate) fn installation_state(unit: &str, updater: &[u8], previous: Option<&[u8]>) -> Vec<u8> {
    let mut state: Value =
        serde_json::from_slice(&initial_state(unit, updater)).expect("constructed JSON");
    if let Some(previous) = previous.and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        && let Some(generation) = previous["helper_generation"]
            .as_str()
            .filter(|s| hex_digest(s))
        && unit.contains(&format!("/deployments/{generation}/prepare-ca-bundle.sh"))
    {
        state["helper_generation"] = previous["helper_generation"].clone();
        state["helper_hash"] = previous["helper_hash"].clone();
        state["created_at"] = previous["created_at"].clone();
        state["image_id"] = previous["image_id"].clone();
        state["signature_verification"] = previous["signature_verification"].clone();
    }
    state.to_string().into_bytes()
}

pub(crate) fn service_is_managed(state: &[u8], service: &[u8]) -> bool {
    serde_json::from_slice::<Value>(state)
        .ok()
        .is_some_and(|state| {
            state["protocol"] == 1 && state["service_hash"].as_str() == Some(hash(service).as_str())
        })
}

pub(crate) fn tool_is_managed(state: &[u8], tool: &[u8]) -> bool {
    let Ok(state) = serde_json::from_slice::<Value>(state) else {
        return false;
    };
    state.get("protocol").and_then(Value::as_u64) == Some(1)
        && state["updater_hashes"].as_array().is_some_and(|hashes| {
            hashes.len() <= 2
                && hashes
                    .iter()
                    .any(|v| v.as_str() == Some(hash(tool).as_str()))
        })
}

fn one<'a>(unit: &'a str, prefix: &str) -> Option<&'a str> {
    let mut values = unit.lines().filter_map(|line| line.strip_prefix(prefix));
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn settings(unit: &str) -> Option<(u16, Channel)> {
    let port = one(unit, "PublishPort=127.0.0.1:")?
        .strip_suffix(":8080")?
        .parse::<u16>()
        .ok()?;
    if port < 1024 {
        return None;
    }
    let channel = match one(unit, "# PullBoard update channel: ")? {
        "stable" => Channel::Stable,
        "nightly" => Channel::Nightly,
        _ => return None,
    };
    Some((port, channel))
}

pub(crate) fn managed_settings(state: &[u8], unit: &str) -> Option<(u16, Channel)> {
    let state: Value = serde_json::from_slice(state).ok()?;
    if state["protocol"] != 1 || state["unit"].as_str()? != unit {
        return None;
    }
    settings(unit)
}

fn text(bytes: &[u8]) -> Result<&str, InstallError> {
    std::str::from_utf8(bytes).map_err(|_| BLOCKED)
}

struct Output {
    success: bool,
    bytes: Vec<u8>,
}

trait Runner {
    fn cosign(&self) -> Result<Option<PathBuf>, InstallError> {
        let path = std::env::var_os("PATH").unwrap_or_else(|| {
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into()
        });
        find_cosign(&path)
    }
    fn generator(&self) -> Result<&'static str, InstallError> {
        generator()
    }
    fn dns_stub(
        &self,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<(), InstallError>> + Send {
        crate::install::runtime::require_dns_stub(cancel)
    }
    fn run(
        &self,
        program: &str,
        args: &[String],
        limit: usize,
        environment: Option<(&str, &Path)>,
        cancel: &CancellationToken,
    ) -> impl Future<Output = Result<Output, InstallError>> + Send;
}

struct Host;
impl Runner for Host {
    async fn run(
        &self,
        program: &str,
        args: &[String],
        limit: usize,
        environment: Option<(&str, &Path)>,
        cancel: &CancellationToken,
    ) -> Result<Output, InstallError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if let Some((key, value)) = environment {
            command.env(key, value);
        }
        let mut child = command.spawn().map_err(|_| FAILED)?;
        let mut stdout = child.stdout.take().ok_or(FAILED)?;
        let operation = async {
            let reader = async {
                let mut bytes = Vec::new();
                (&mut stdout)
                    .take((limit + 1) as u64)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|_| FAILED)?;
                if bytes.len() > limit {
                    return Err(FAILED);
                }
                Ok(bytes)
            };
            let (status, bytes) =
                tokio::try_join!(async { child.wait().await.map_err(|_| FAILED) }, reader)?;
            Ok(Output {
                success: status.success(),
                bytes,
            })
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(InstallError("deployment update cancelled")),
            result = tokio::time::timeout(Duration::from_secs(180), operation) => result.map_err(|_| FAILED)?,
        }
    }
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).to_owned()).collect()
}

async fn checked(
    runner: &impl Runner,
    program: &str,
    arguments: &[&str],
    limit: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, InstallError> {
    let output = runner
        .run(program, &args(arguments), limit, None, cancel)
        .await?;
    if !output.success {
        return Err(FAILED);
    }
    Ok(output.bytes)
}

async fn verify_signature(
    runner: &impl Runner,
    image: &str,
    channel: Channel,
    cancel: &CancellationToken,
) -> Result<SignatureVerification, InstallError> {
    let Some(program) = runner.cosign()? else {
        eprintln!(
            "PullBoard: cosign not found on PATH; signature not verified (registry HTTPS and digest matching only)."
        );
        return Ok(SignatureVerification::CosignUnavailable);
    };
    // Resolve once. In particular, ENOENT during exec can mean a broken loader
    // or a disappearing verifier, not that optional verification may be skipped.
    let program = program.to_str().ok_or(COSIGN_UNUSABLE)?;
    checked(runner, program, &[
        "verify", "--certificate-oidc-issuer", "https://token.actions.githubusercontent.com",
        "--certificate-identity-regexp",
        if channel == Channel::Stable {
            r"^https://github\.com/pbrezina/pullboard/\.github/workflows/publish\.yml@refs/tags/v[0-9][a-zA-Z0-9._-]*$"
        } else {
            r"^https://github\.com/pbrezina/pullboard/\.github/workflows/publish\.yml@refs/heads/master$"
        },
        image,
    ], LIMIT, cancel).await.map_err(|_| InstallError("candidate signature verification failed; check cosign, channel identity and transparency access"))?;
    Ok(SignatureVerification::Verified)
}

async fn asset(
    runner: &impl Runner,
    image: &str,
    name: &str,
    limit: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, InstallError> {
    // This starts only /bin/cat in a credential-free, networkless throwaway container.
    // Never use the application's entrypoint, mounts, ports or daemon sockets.
    checked(
        runner,
        "podman",
        &[
            "--remote=false",
            "run",
            "--rm",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=all",
            "--security-opt=no-new-privileges",
            "--user=10001:10001",
            "--entrypoint=/bin/cat",
            image,
            &format!("{ASSETS}/{name}"),
        ],
        limit,
        cancel,
    )
    .await
}

struct Scratch(PathBuf, u64, u64);
impl Scratch {
    fn new(base: &Path) -> Result<Self, InstallError> {
        for serial in 0..32 {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| FAILED)?
                .as_nanos();
            let path = base.join(format!(
                "pullboard-deployment-{}-{time}-{serial}",
                std::process::id()
            ));
            match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => {
                    let metadata = std::fs::symlink_metadata(&path).map_err(|_| FAILED)?;
                    return Ok(Self(path, metadata.dev(), metadata.ino()));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(FAILED),
            }
        }
        Err(FAILED)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.0)
            .is_ok_and(|m| m.is_dir() && m.dev() == self.1 && m.ino() == self.2)
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn generator() -> Result<&'static str, InstallError> {
    [
        "/usr/libexec/podman/quadlet",
        "/usr/lib/systemd/system-generators/podman-system-generator",
        "/usr/libexec/podman/podman-system-generator",
        "/usr/lib/systemd/user-generators/podman-user-generator",
    ]
    .into_iter()
    .find(|path| Path::new(path).is_file())
    .ok_or(FAILED)
}

async fn validate_generated(
    runner: &impl Runner,
    unit: &str,
    private_parent: &Path,
    cancel: &CancellationToken,
) -> Result<(), InstallError> {
    let scratch = Scratch::new(private_parent)?;
    let units = scratch.0.join("units");
    let output = scratch.0.join("output");
    std::fs::create_dir(&units).map_err(|_| FAILED)?;
    std::fs::create_dir(&output).map_err(|_| FAILED)?;
    std::fs::write(units.join("pullboard.container"), unit).map_err(|_| FAILED)?;
    let generated = runner
        .run(
            runner.generator()?,
            &args(&[
                "--user",
                output.to_str().ok_or(FAILED)?,
                output.to_str().ok_or(FAILED)?,
                output.to_str().ok_or(FAILED)?,
            ]),
            LIMIT,
            Some(("QUADLET_UNIT_DIRS", &units)),
            cancel,
        )
        .await?;
    if !generated.success || !output.join("pullboard.service").is_file() {
        return Err(BLOCKED);
    }
    Ok(())
}

fn validate_template(template: &str) -> Result<(), InstallError> {
    // Protocol v1 fixes the startup dependency graph and host privilege boundary.
    // New capabilities need a deliberately upgraded protocol, never a guessed migration.
    let supplied = include_str!("../../deploy/systemd/pullboard.container");
    fn section<'a>(unit: &'a str, name: &str) -> Option<&'a str> {
        let (_, tail) = unit.split_once(name)?;
        Some(tail.split("\n[").next()?.trim())
    }
    if settings(template) != Some((3333, Channel::Stable))
        || template.len() > LIMIT
        || template.contains('\0')
        || section(template, "[Unit]\n") != section(supplied, "[Unit]\n")
        || template
            .lines()
            .filter(|l| l.starts_with('['))
            .collect::<Vec<_>>()
            != ["[Unit]", "[Container]", "[Service]", "[Install]"]
    {
        return Err(BLOCKED);
    }
    for line in [
        "ContainerName=pullboard",
        "Image=ghcr.io/pbrezina/pullboard:latest",
        "Pull=never",
        "PublishPort=127.0.0.1:3333:8080",
        "Network=pasta:--dns-host,127.0.0.53",
        "DNS=169.254.1.1",
        "UserNS=keep-id",
        "User=%U",
        "Group=%G",
        "ReadOnly=true",
        "DropCapability=all",
        "NoNewPrivileges=true",
        "Tmpfs=/data:rw,nosuid,nodev,noexec,size=64m,mode=0700,U",
        "WantedBy=graphical-session.target",
    ] {
        let prefix = line.split_once('=').ok_or(BLOCKED)?.0.to_owned() + "=";
        if one(template, &prefix) != line.strip_prefix(&prefix) {
            return Err(BLOCKED);
        }
    }
    // Refuse new directives until this protocol's validator understands their effects.
    for name in ["[Unit]\n", "[Container]\n", "[Service]\n", "[Install]\n"] {
        let candidate = section(template, name).ok_or(BLOCKED)?;
        let original = section(supplied, name).ok_or(BLOCKED)?;
        for line in candidate
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            if line.ends_with('\\') || line.trim_start() != line {
                return Err(BLOCKED);
            }
            let key = line.split_once('=').ok_or(BLOCKED)?.0;
            if !original.lines().any(|s| s.starts_with(&format!("{key}="))) {
                return Err(BLOCKED);
            }
            if key != "Volume" && one(candidate, &format!("{key}=")).is_none() {
                return Err(BLOCKED);
            }
        }
    }
    if template
        .lines()
        .filter(|l| l.starts_with("Volume="))
        .collect::<Vec<_>>()
        != supplied
            .lines()
            .filter(|l| l.starts_with("Volume="))
            .collect::<Vec<_>>()
        || one(template, "ExecStartPre=") != one(supplied, "ExecStartPre=")
    {
        return Err(BLOCKED);
    }
    Ok(())
}

async fn candidate(
    files: &mut DeploymentFiles,
    runner: &impl Runner,
    cancel: &CancellationToken,
) -> Result<SignatureVerification, InstallError> {
    let old_unit = text(files.read(0).ok_or(CHANGED)?)?.to_owned();
    let old_state = files.read(1).ok_or(CHANGED)?.to_vec();
    let old_tool = files.read(2).ok_or(CHANGED)?.to_vec();
    let (port, channel) = managed_settings(&old_state, &old_unit).ok_or(CHANGED)?;
    if !tool_is_managed(&old_state, &old_tool)
        || !files
            .read(3)
            .is_some_and(|service| service_is_managed(&old_state, service))
    {
        return Err(CHANGED);
    }
    generated_owned(files, runner, None, cancel).await?;
    checked(
        runner,
        "podman",
        &[
            "--remote=false",
            "pull",
            "--tls-verify=true",
            "--quiet",
            channel.image(),
        ],
        LIMIT,
        cancel,
    )
    .await?;
    let inspected = checked(
        runner,
        "podman",
        &[
            "--remote=false",
            "image",
            "inspect",
            channel.image(),
            "--format=json",
        ],
        LIMIT,
        cancel,
    )
    .await?;
    let inspected: Value = serde_json::from_slice(&inspected).map_err(|_| BLOCKED)?;
    let image = inspected[0]["Id"]
        .as_str()
        .and_then(normalize_image_id)
        .ok_or(InstallError(
            "candidate image ID is not a full SHA-256 digest",
        ))?;
    let created = inspected[0]["Created"].as_str().ok_or(BLOCKED)?;
    let created_time = chrono::DateTime::parse_from_rfc3339(created).map_err(|_| BLOCKED)?;
    let previous: Value = serde_json::from_slice(&old_state).map_err(|_| CHANGED)?;
    if let Some(prior) = previous["created_at"].as_str() {
        let prior = chrono::DateTime::parse_from_rfc3339(prior).map_err(|_| CHANGED)?;
        if created_time < prior
            || (created_time == prior && previous["image_id"].as_str() != Some(image.as_str()))
        {
            return Err(InstallError(
                "automatic image downgrade or ambiguous creation revision rejected",
            ));
        }
    }
    let references = inspected[0]["RepoDigests"].as_array().ok_or(BLOCKED)?;
    let reference = references
        .iter()
        .filter_map(Value::as_str)
        .find(|s| pinned(s))
        .ok_or(BLOCKED)?
        .to_owned();
    let signature = verify_signature(runner, &reference, channel, cancel).await?;
    let manifest = asset(runner, &image, "deployment.json", LIMIT, cancel).await?;
    let manifest: Value = serde_json::from_slice(&manifest).map_err(|_| BLOCKED)?;
    if manifest != json!({"protocol":1}) {
        return Err(BLOCKED);
    }
    let template = asset(runner, &image, "pullboard.container", LIMIT, cancel).await?;
    let template = text(&template)?;
    validate_template(template)?;
    let helper = asset(runner, &image, "prepare-ca-bundle.sh", LIMIT, cancel).await?;
    if !helper.starts_with(b"#!/bin/sh\n") || helper.contains(&0) {
        return Err(BLOCKED);
    }
    let tool = asset(runner, &image, "pullboard-update", MAX_TOOL, cancel).await?;
    if !valid_tool(&tool) {
        return Err(BLOCKED);
    }
    // Check current host requirements before making any deployment publication.
    let help = checked(runner, "pasta", &["--help"], LIMIT, cancel).await?;
    if !crate::install::runtime::supports_dns_forwarding(text(&help)?) {
        return Err(BLOCKED);
    }
    checked(
        runner,
        "systemctl",
        &["is-active", "--quiet", "systemd-resolved.service"],
        LIMIT,
        cancel,
    )
    .await?;
    runner.dns_stub(cancel).await?;
    let generation = hash(&[reference.as_bytes(), template.as_bytes(), &helper].concat());
    files.generation(&generation, &helper)?;
    let unit = template
        .replace(
            "Image=ghcr.io/pbrezina/pullboard:latest",
            &format!("Image={reference}"),
        )
        .replace(
            "# PullBoard update channel: stable",
            if channel == Channel::Stable {
                "# PullBoard update channel: stable"
            } else {
                "# PullBoard update channel: nightly"
            },
        )
        .replace("127.0.0.1:3333:8080", &format!("127.0.0.1:{port}:8080"))
        .replace(
            "%h/.config/pullboard/prepare-ca-bundle.sh",
            &format!("%h/.config/pullboard/deployments/{generation}/prepare-ca-bundle.sh"),
        );
    validate_generated(
        runner,
        &unit,
        &files.home().join(".config/pullboard"),
        cancel,
    )
    .await?;
    files.ensure_unchanged()?;
    let parsed_old: Value = serde_json::from_slice(&old_state).map_err(|_| CHANGED)?;
    let state = json!({"protocol":1,"unit":unit,"updater_hashes":[hash(&old_tool),hash(&tool)],
        "bootstrap_helper_hash":parsed_old["bootstrap_helper_hash"],
        "service_hash":parsed_old["service_hash"],
        "helper_generation":generation, "helper_hash":hash(&helper),
        "created_at":created, "image_id":image,
        "signature_verification":signature.as_str(),
        "previous_unit":if unit == old_unit { parsed_old["previous_unit"].clone() } else { json!(old_unit) }
    }).to_string().into_bytes();
    if unit.len() > LIMIT || state.len() > LIMIT {
        return Err(BLOCKED);
    }
    if unit != old_unit {
        let journal = json!({"old_unit":old_unit,"old_state":text(&old_state)?,
            "new_unit":unit,"new_state":text(&state)?})
        .to_string()
        .into_bytes();
        if journal.len() > LIMIT {
            return Err(BLOCKED);
        }
        files.write(4, &journal)?;
        files.write(0, unit.as_bytes())?;
        files.write(1, &state)?;
        checked(
            runner,
            "systemctl",
            &["--user", "daemon-reload"],
            LIMIT,
            cancel,
        )
        .await?;
        generated_owned(files, runner, Some(&reference), cancel).await?;
        files.ensure_unchanged()?;
        files.remove_journal()?;
    }
    // State authorizes both tools before replacing the executable. Either version
    // remains usable after a crash here; tools must retain protocol-v1 compatibility.
    if files.read(1) != Some(state.as_slice()) {
        files.write(1, &state)?;
    }
    if tool != old_tool {
        files.write(2, &tool)?;
    }
    Ok(signature)
}

async fn generated_owned(
    files: &DeploymentFiles,
    runner: &impl Runner,
    image: Option<&str>,
    cancel: &CancellationToken,
) -> Result<(), InstallError> {
    let result = checked(
        runner,
        "systemctl",
        &[
            "--user",
            "show",
            "pullboard.service",
            "--property=LoadState,SourcePath,FragmentPath,ExecStart",
        ],
        LIMIT,
        cancel,
    )
    .await?;
    let properties = text(&result)?;
    let source = one(properties, "SourcePath=").ok_or(CHANGED)?;
    let expected_fragment = format!(
        "/run/user/{}/systemd/generator/pullboard.service",
        rustix::process::geteuid().as_raw()
    );
    if one(properties, "LoadState=") != Some("loaded")
        || one(properties, "FragmentPath=") != Some(expected_fragment.as_str())
        || std::fs::canonicalize(source).ok()
            != Some(
                files
                    .home()
                    .join(".config/containers/systemd/pullboard.container"),
            )
        || image.is_some_and(|image| {
            !one(properties, "ExecStart=").is_some_and(|command| command.contains(image))
        })
    {
        return Err(InstallError(
            "generated PullBoard service ownership or image could not be verified",
        ));
    }
    Ok(())
}

async fn recover(
    files: &mut DeploymentFiles,
    runner: &impl Runner,
    cancel: &CancellationToken,
) -> Result<(), InstallError> {
    let Some(journal) = files.read(4) else {
        return Ok(());
    };
    let journal: Value = serde_json::from_slice(journal).map_err(|_| CHANGED)?;
    let old_unit = journal["old_unit"].as_str().ok_or(CHANGED)?;
    let old_state = journal["old_state"].as_str().ok_or(CHANGED)?;
    let new_unit = journal["new_unit"].as_str().ok_or(CHANGED)?;
    let new_state = journal["new_state"].as_str().ok_or(CHANGED)?;
    if ![old_unit.as_bytes(), new_unit.as_bytes()].contains(&files.read(0).ok_or(CHANGED)?)
        || ![old_state.as_bytes(), new_state.as_bytes()].contains(&files.read(1).ok_or(CHANGED)?)
        || managed_settings(old_state.as_bytes(), old_unit).is_none()
        || managed_settings(new_state.as_bytes(), new_unit).is_none()
    {
        return Err(CHANGED);
    }
    files.write(0, old_unit.as_bytes())?;
    files.write(1, old_state.as_bytes())?;
    checked(
        runner,
        "systemctl",
        &["--user", "daemon-reload"],
        LIMIT,
        cancel,
    )
    .await?;
    files.remove_journal()
}

async fn last_good(
    files: &DeploymentFiles,
    runner: &impl Runner,
    cancel: &CancellationToken,
) -> bool {
    if files.ensure_unchanged().is_err() {
        return false;
    }
    let Some(unit) = files.read(0).and_then(|b| std::str::from_utf8(b).ok()) else {
        return false;
    };
    let Some(state) = files.read(1) else {
        return false;
    };
    let Some(tool) = files.read(2) else {
        return false;
    };
    if managed_settings(state, unit).is_none() || !tool_is_managed(state, tool) {
        return false;
    }
    if !files
        .read(3)
        .is_some_and(|service| service_is_managed(state, service))
    {
        return false;
    }
    let Ok(metadata) = serde_json::from_slice::<Value>(state) else {
        return false;
    };
    let Some(expected) = metadata["helper_hash"].as_str() else {
        return false;
    };
    if !files.helper_matches(metadata["helper_generation"].as_str(), expected) {
        return false;
    }
    let Some(image) = one(unit, "Image=") else {
        return false;
    };
    pinned(image)
        && generated_owned(files, runner, Some(image), cancel)
            .await
            .is_ok()
        && checked(
            runner,
            "podman",
            &["--remote=false", "image", "exists", image],
            LIMIT,
            cancel,
        )
        .await
        .is_ok()
}

/// Update deployment files only. Activation belongs to the waiting systemd job.
pub async fn update(cancel: &CancellationToken) -> Result<&'static str, InstallError> {
    let home = std::env::var_os("HOME").ok_or(FAILED)?;
    let paths = Paths::for_home(home.into())?;
    update_with(paths, &Host, cancel).await
}

async fn update_with(
    paths: Paths,
    runner: &impl Runner,
    cancel: &CancellationToken,
) -> Result<&'static str, InstallError> {
    let mut files = DeploymentFiles::open(paths)?;
    recover(&mut files, runner, cancel).await?;
    match candidate(&mut files, runner, cancel).await {
        Ok(SignatureVerification::Verified) => Ok(
            "Matching image and deployment prepared; signature verified with cosign; no application start/restart requested.",
        ),
        Ok(SignatureVerification::CosignUnavailable) => Ok(
            "Matching image and deployment prepared; cosign unavailable, signature not verified; no application start/restart requested.",
        ),
        Err(error) => {
            let recovery = CancellationToken::new();
            recover(&mut files, runner, &recovery).await?;
            if !cancel.is_cancelled() && last_good(&files, runner, &recovery).await {
                eprintln!("PullBoard update not applied: {error}");
                Ok("Using the complete cached last-good deployment.")
            } else {
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::PermissionsExt,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };
    const TEST_COSIGN: &str = "/test-tools/cosign";

    fn executable(marker: u8) -> Vec<u8> {
        let mut bytes = vec![0; 121];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16] = 2;
        bytes[18] = 62;
        bytes[32] = 64;
        bytes[54] = 56;
        bytes[56] = 1;
        bytes[64] = 1;
        bytes[120] = marker;
        bytes
    }

    #[test]
    #[ignore = "requires PULLBOARD_TEST_UPDATER pointing to an actual release artifact"]
    fn release_artifact_passes_static_host_executable_validation() {
        let path =
            std::env::var_os("PULLBOARD_TEST_UPDATER").expect("explicit release fixture path");
        let bytes = std::fs::read(path).unwrap();
        assert!(
            valid_tool(&bytes),
            "release executable must be portable static Linux x86-64 ELF"
        );
    }

    struct Fake {
        root: PathBuf,
        calls: Mutex<Vec<(String, Vec<String>)>>,
        template: String,
        signed: bool,
        cosign_available: bool,
        cosign_broken: bool,
        cosign_exec_error: bool,
        offline: bool,
        generator_ok: bool,
        stub_ok: bool,
        image_id: String,
        created: &'static str,
        reload_failures: AtomicUsize,
    }
    impl Fake {
        fn new(root: &Path) -> Self {
            Self {
                root: root.to_owned(),
                calls: Mutex::new(Vec::new()),
                template: include_str!("../../deploy/systemd/pullboard.container").into(),
                signed: true,
                cosign_available: true,
                cosign_broken: false,
                cosign_exec_error: false,
                offline: false,
                generator_ok: true,
                stub_ok: true,
                image_id: "a".repeat(64),
                created: "2026-12-08T00:00:00Z",
                reload_failures: AtomicUsize::new(0),
            }
        }
    }
    impl Runner for Fake {
        fn cosign(&self) -> Result<Option<PathBuf>, InstallError> {
            if self.cosign_broken {
                return Err(COSIGN_UNUSABLE);
            }
            Ok(self.cosign_available.then(|| PathBuf::from(TEST_COSIGN)))
        }
        fn generator(&self) -> Result<&'static str, InstallError> {
            Ok("quadlet-test-generator")
        }
        async fn dns_stub(&self, _: &CancellationToken) -> Result<(), InstallError> {
            if self.stub_ok { Ok(()) } else { Err(BLOCKED) }
        }
        async fn run(
            &self,
            program: &str,
            a: &[String],
            limit: usize,
            environment: Option<(&str, &Path)>,
            cancel: &CancellationToken,
        ) -> Result<Output, InstallError> {
            assert!(!cancel.is_cancelled());
            self.calls
                .lock()
                .unwrap()
                .push((program.into(), a.to_vec()));
            let mut success = true;
            let mut bytes = Vec::new();
            match program {
                "podman" if a.get(1).is_some_and(|s| s == "pull") => {
                    assert!(a.iter().any(|argument| argument == "--tls-verify=true"));
                    success = !self.offline;
                }
                "podman" if a.get(1).is_some_and(|s| s == "image") => {
                    if a[2] == "inspect" {
                        bytes = json!([{"Id":self.image_id, "Created":self.created,
                            "RepoDigests":[format!("{REPOSITORY}@sha256:{}", "b".repeat(64))]}])
                        .to_string()
                        .into_bytes();
                    } else {
                        assert_eq!(a[2], "exists");
                    }
                }
                "podman" if a.get(1).is_some_and(|s| s == "run") => {
                    assert!(a.iter().any(|s| s == "--network=none"));
                    assert!(a.iter().any(|s| s == "--entrypoint=/bin/cat"));
                    assert_eq!(a[a.len() - 2], format!("sha256:{}", "a".repeat(64)));
                    let file = a.last().unwrap().rsplit('/').next().unwrap();
                    bytes = match file {
                        "deployment.json" => br#"{"protocol":1}"#.to_vec(),
                        "pullboard.container" => self.template.as_bytes().to_vec(),
                        "prepare-ca-bundle.sh" => {
                            b"#!/bin/sh\n# verified fixture\nexit 0\n".to_vec()
                        }
                        "pullboard-update" => executable(1),
                        _ => panic!("unexpected deployment asset"),
                    };
                }
                TEST_COSIGN => {
                    if self.cosign_exec_error {
                        return Err(FAILED);
                    }
                    success = self.signed;
                    bytes = b"SECRET_SIGNATURE_RESPONSE".to_vec();
                }
                "pasta" => bytes = b"--dns-host ADDR --dns-forward ADDR".to_vec(),
                "quadlet-test-generator" => {
                    success = self.generator_ok;
                    if success {
                        let input = environment.unwrap().1.join("pullboard.container");
                        std::fs::write(
                            Path::new(&a[1]).join("pullboard.service"),
                            std::fs::read(input).unwrap(),
                        )
                        .unwrap();
                    }
                }
                "systemctl" if a.iter().any(|s| s == "daemon-reload") => {
                    if self.reload_failures.load(Ordering::SeqCst) > 0 {
                        self.reload_failures.fetch_sub(1, Ordering::SeqCst);
                        success = false;
                    }
                }
                "systemctl" if a.iter().any(|s| s == "show") => {
                    let path = self
                        .root
                        .join(".config/containers/systemd/pullboard.container");
                    let unit = std::fs::read_to_string(&path).unwrap();
                    bytes = format!(
                        "LoadState=loaded\nSourcePath={}\nFragmentPath=/run/user/{}/systemd/generator/pullboard.service\nExecStart=podman run {}\n",
                        path.display(), rustix::process::geteuid().as_raw(), one(&unit, "Image=").unwrap())
                    .into_bytes();
                }
                "systemctl" => assert_eq!(
                    a,
                    &args(&["is-active", "--quiet", "systemd-resolved.service"])
                ),
                _ => panic!("unexpected host command"),
            }
            assert!(bytes.len() <= limit);
            Ok(Output { success, bytes })
        }
    }

    fn fixture() -> (tempfile::TempDir, Paths, Fake, String) {
        let root = tempfile::Builder::new()
            .prefix("pullboard-maintenance-test-")
            .tempdir()
            .unwrap();
        let paths = Paths::for_home(root.path().into()).unwrap();
        for dir in [
            ".config/pullboard",
            ".config/containers/systemd",
            ".config/systemd/user",
        ] {
            std::fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        let unit = crate::install::render_quadlet(4567, Channel::Nightly)
            .unwrap()
            .replace(
                Channel::Nightly.image(),
                &format!("{REPOSITORY}@sha256:{}", "c".repeat(64)),
            );
        std::fs::write(paths.quadlet(), &unit).unwrap();
        std::fs::write(
            root.path().join(".config/pullboard/deployment.json"),
            initial_state(&unit, &executable(0)),
        )
        .unwrap();
        std::fs::write(
            root.path().join(".config/pullboard/pullboard-update"),
            executable(0),
        )
        .unwrap();
        std::fs::write(
            root.path().join(".config/pullboard/prepare-ca-bundle.sh"),
            include_bytes!("../../scripts/prepare-ca-bundle.sh"),
        )
        .unwrap();
        std::fs::write(
            root.path()
                .join(".config/systemd/user/pullboard-update.service"),
            UPDATE_SERVICE,
        )
        .unwrap();
        // An unreadable/symlinked application configuration must never be traversed.
        std::os::unix::fs::symlink(
            "/does-not-exist/never-read-application-yaml",
            paths.config(),
        )
        .unwrap();
        let runner = Fake::new(root.path());
        (root, paths, runner, unit)
    }

    #[test]
    fn image_ids_require_a_full_lowercase_sha256_digest_with_only_an_optional_prefix() {
        let digest = "a".repeat(64);
        let canonical = format!("sha256:{digest}");
        assert_eq!(normalize_image_id(&digest), Some(canonical.clone()));
        assert_eq!(normalize_image_id(&canonical), Some(canonical.clone()));
        for invalid in [
            String::new(),
            "a".repeat(12),
            "a".repeat(63),
            "a".repeat(65),
            "A".repeat(64),
            "g".repeat(64),
            format!(" {digest}"),
            format!("{digest}\n"),
            "sha256:".to_owned(),
            format!("sha256:sha256:{digest}"),
            format!("sha512:{digest}"),
            format!("{REPOSITORY}@{canonical}"),
        ] {
            assert!(normalize_image_id(&invalid).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn manifest_and_unit_validation_reject_unknown_privileges_graphs_and_duplicates() {
        let template = include_str!("../../deploy/systemd/pullboard.container");
        assert!(validate_template(template).is_ok());
        for changed in [
            template.replace("PublishPort=127.0.0.1:", "PublishPort=0.0.0.0:"),
            template.replace("After=pullboard-update.service", "After=other.service"),
            template.replace("ReadOnly=true", "ReadOnly=false"),
            template.replace("Group=%G", "Group=%G\nPrivileged=true"),
            template.replace("DNS=169.254.1.1", "DNS=169.254.1.1\nDNS=192.0.2.53"),
            template.replace(
                "Volume=%h/.config/pullboard/config.yaml:/app/config.yaml:ro,Z",
                "Volume=%h:/host:rw",
            ),
            template.replace("[Service]", "[Service]\nExecStart=/bin/evil"),
            template
                .replace("NoNewPrivileges=true\n", "")
                .replace("[Service]\n", "[Service]\nNoNewPrivileges=true\n"),
            template.replace(
                "Environment=SSL_CERT_FILE=",
                "Environment=escape\\\n# SSL_CERT_FILE=",
            ),
        ] {
            assert!(validate_template(&changed).is_err());
        }
        assert!(valid_tool(&executable(0)));
        let mut dynamic = executable(0);
        dynamic[64] = 3;
        assert!(!valid_tool(&dynamic));
        let mut invalid = executable(0);
        invalid[32..40].fill(255);
        assert!(!valid_tool(&invalid));
        for prefix in 0..invalid.len() {
            let _ = valid_tool(&invalid[..prefix]);
        }
        assert!(!valid_tool(b"#!/bin/sh\n"));
        assert!(!pinned("ghcr.io/other/project@sha256:aaaaaaaa"));
    }

    #[tokio::test]
    async fn absent_cosign_allows_first_install_and_records_unverified_acceptance() {
        let (root, paths, mut runner, _) = fixture();
        let initial = crate::install::render_quadlet(4567, Channel::Nightly).unwrap();
        std::fs::write(paths.quadlet(), &initial).unwrap();
        std::fs::write(
            root.path().join(".config/pullboard/deployment.json"),
            initial_state(&initial, &executable(0)),
        )
        .unwrap();
        runner.cosign_available = false;
        runner.signed = false;
        let result = update_with(paths.clone(), &runner, &CancellationToken::new())
            .await
            .unwrap();
        assert!(result.contains("signature not verified"));
        let state: Value = serde_json::from_slice(
            &std::fs::read(root.path().join(".config/pullboard/deployment.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(state["signature_verification"], "cosign_unavailable");
        assert!(
            one(&std::fs::read_to_string(paths.quadlet()).unwrap(), "Image=").is_some_and(pinned)
        );
        assert!(
            !runner
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(p, _)| p == TEST_COSIGN)
        );
    }

    #[tokio::test]
    async fn installed_verifier_failure_cannot_bootstrap_unsigned_without_a_cache() {
        let (root, paths, mut runner, _) = fixture();
        let initial = crate::install::render_quadlet(4567, Channel::Nightly).unwrap();
        std::fs::write(paths.quadlet(), &initial).unwrap();
        std::fs::write(
            root.path().join(".config/pullboard/deployment.json"),
            initial_state(&initial, &executable(0)),
        )
        .unwrap();
        runner.signed = false;
        let error = update_with(paths.clone(), &runner, &CancellationToken::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("signature verification failed"));
        assert!(!error.to_string().contains("SECRET_SIGNATURE_RESPONSE"));
        assert_eq!(std::fs::read_to_string(paths.quadlet()).unwrap(), initial);
        assert!(
            !runner
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(p, a)| p == "podman" && a[1] == "run")
        );
    }

    #[tokio::test]
    async fn removing_cosign_after_a_verified_update_is_opportunistic_not_sticky() {
        let (root, paths, mut runner, _) = fixture();
        update_with(paths.clone(), &runner, &CancellationToken::new())
            .await
            .unwrap();
        runner.calls.lock().unwrap().clear();
        runner.cosign_available = false;
        runner.signed = false;
        let result = update_with(paths, &runner, &CancellationToken::new())
            .await
            .unwrap();
        assert!(result.contains("signature not verified"));
        let state: Value = serde_json::from_slice(
            &std::fs::read(root.path().join(".config/pullboard/deployment.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(state["signature_verification"], "cosign_unavailable");
        assert!(
            !runner
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(p, _)| p == TEST_COSIGN)
        );
    }

    #[test]
    fn verifier_discovery_skips_only_absence_and_preserves_search_order() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let path = std::env::join_paths([&first, &second]).unwrap();
        assert_eq!(find_cosign(&path).unwrap(), None);
        let program = second.join("cosign");
        std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(find_cosign(&path).unwrap(), Some(program));
        let first_program = first.join("cosign");
        std::os::unix::fs::symlink("missing-target", &first_program).unwrap();
        assert_eq!(find_cosign(&path), Err(COSIGN_UNUSABLE));
        std::fs::remove_file(&first_program).unwrap();
        std::fs::write(&first_program, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&first_program, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(find_cosign(&path), Err(COSIGN_UNUSABLE));
        std::fs::set_permissions(&first_program, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(find_cosign(&path).unwrap(), Some(first_program));
    }

    #[tokio::test]
    async fn missing_interpreter_during_exec_is_not_mistaken_for_an_absent_verifier() {
        struct BrokenExecutable(PathBuf);
        impl Runner for BrokenExecutable {
            fn cosign(&self) -> Result<Option<PathBuf>, InstallError> {
                Ok(Some(self.0.clone()))
            }
            async fn run(
                &self,
                program: &str,
                args: &[String],
                limit: usize,
                environment: Option<(&str, &Path)>,
                cancel: &CancellationToken,
            ) -> Result<Output, InstallError> {
                Host.run(program, args, limit, environment, cancel).await
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("cosign");
        std::fs::write(
            &program,
            format!("#!{}\n", directory.path().join("missing-loader").display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = std::env::join_paths([directory.path()]).unwrap();
        assert_eq!(find_cosign(&path).unwrap(), Some(program.clone()));
        let result = verify_signature(
            &BrokenExecutable(program),
            &format!("{REPOSITORY}@sha256:{}", "a".repeat(64)),
            Channel::Nightly,
            &CancellationToken::new(),
        )
        .await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("signature verification failed")
        );
    }

    #[tokio::test]
    async fn malformed_image_id_cannot_bootstrap_a_deployment_or_extract_assets() {
        let (root, paths, mut runner, _) = fixture();
        let initial = crate::install::render_quadlet(4567, Channel::Nightly).unwrap();
        std::fs::write(paths.quadlet(), &initial).unwrap();
        let state_path = root.path().join(".config/pullboard/deployment.json");
        let initial_state = initial_state(&initial, &executable(0));
        std::fs::write(&state_path, &initial_state).unwrap();
        runner.image_id = "a".repeat(12);

        let error = update_with(paths.clone(), &runner, &CancellationToken::new())
            .await
            .unwrap_err();

        assert_eq!(
            error.to_string(),
            "candidate image ID is not a full SHA-256 digest"
        );
        assert_eq!(std::fs::read_to_string(paths.quadlet()).unwrap(), initial);
        assert_eq!(std::fs::read(state_path).unwrap(), initial_state);
        assert!(
            !runner
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(p, a)| p == TEST_COSIGN || (p == "podman" && a[1] == "run"))
        );
    }

    #[tokio::test]
    async fn first_install_normalizes_bare_and_prefixed_image_ids_across_refreshes() {
        for prefix in ["", "sha256:"] {
            let (root, paths, mut runner, _) = fixture();
            let initial = crate::install::render_quadlet(4567, Channel::Nightly).unwrap();
            std::fs::write(paths.quadlet(), &initial).unwrap();
            let state_path = root.path().join(".config/pullboard/deployment.json");
            std::fs::write(&state_path, initial_state(&initial, &executable(0))).unwrap();
            runner.image_id = format!("{prefix}{}", "a".repeat(64));

            let result = update_with(paths.clone(), &runner, &CancellationToken::new())
                .await
                .unwrap();
            assert!(result.contains("prepared"));
            let state: Value =
                serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
            assert_eq!(state["image_id"], format!("sha256:{}", "a".repeat(64)));
            assert!(
                std::fs::read_to_string(paths.quadlet())
                    .unwrap()
                    .contains(&format!("Image={REPOSITORY}@sha256:{}", "b".repeat(64)))
            );

            // A change in inspect formatting is not a new image at the same timestamp.
            runner.image_id = format!(
                "{}{}",
                if prefix.is_empty() { "sha256:" } else { "" },
                "a".repeat(64)
            );
            assert!(
                update_with(paths, &runner, &CancellationToken::new())
                    .await
                    .unwrap()
                    .contains("prepared")
            );
        }
    }

    #[tokio::test]
    async fn verified_candidate_pins_exact_image_preserves_settings_and_never_starts_application() {
        let (root, paths, runner, _) = fixture();
        let result = update_with(paths.clone(), &runner, &CancellationToken::new())
            .await
            .unwrap();
        assert!(result.contains("prepared"));
        let unit = std::fs::read_to_string(paths.quadlet()).unwrap();
        assert!(unit.contains(&format!("Image={REPOSITORY}@sha256:{}", "b".repeat(64))));
        assert!(unit.contains("127.0.0.1:4567:8080"));
        assert!(unit.contains("# PullBoard update channel: nightly"));
        assert!(unit.contains("/deployments/"));
        let tool = root.path().join(".config/pullboard/pullboard-update");
        assert_eq!(
            std::fs::metadata(&tool).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(std::fs::read(tool).unwrap(), executable(1));
        let state = std::fs::read(root.path().join(".config/pullboard/deployment.json")).unwrap();
        assert_eq!(
            managed_settings(&state, &unit),
            Some((4567, Channel::Nightly))
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&state).unwrap()["signature_verification"],
            "verified"
        );
        assert!(paths.config().is_symlink());
        let calls = runner.calls.lock().unwrap();
        let verify = calls.iter().position(|(p, _)| p == TEST_COSIGN).unwrap();
        let extraction = calls
            .iter()
            .position(|(p, a)| p == "podman" && a[1] == "run")
            .unwrap();
        assert!(verify < extraction);
        assert!(!calls.iter().any(|(p, a)| {
            p == "systemctl"
                && a.iter()
                    .any(|s| ["start", "restart", "stop"].contains(&s.as_str()))
        }));
    }

    #[tokio::test]
    async fn untrusted_offline_incompatible_and_missing_prerequisite_candidates_retain_last_good() {
        for failure in [
            "signature",
            "verifier_lookup",
            "verifier_exec",
            "offline",
            "template",
            "generator",
            "stub",
        ] {
            let (root, paths, mut runner, previous) = fixture();
            let state_path = root.path().join(".config/pullboard/deployment.json");
            let previous_state = std::fs::read(&state_path).unwrap();
            match failure {
                "signature" => runner.signed = false,
                "verifier_lookup" => runner.cosign_broken = true,
                "verifier_exec" => runner.cosign_exec_error = true,
                "offline" => runner.offline = true,
                "template" => runner.template.push_str("ExecStart=/bin/evil\n"),
                "generator" => runner.generator_ok = false,
                "stub" => runner.stub_ok = false,
                _ => unreachable!(),
            }
            let result = update_with(paths.clone(), &runner, &CancellationToken::new())
                .await
                .unwrap();
            assert!(result.contains("last-good"));
            assert_eq!(std::fs::read_to_string(paths.quadlet()).unwrap(), previous);
            assert_eq!(std::fs::read(state_path).unwrap(), previous_state);
            assert_eq!(
                std::fs::read(root.path().join(".config/pullboard/pullboard-update")).unwrap(),
                executable(0)
            );
            if ["signature", "verifier_lookup", "verifier_exec"].contains(&failure) {
                assert!(
                    !runner
                        .calls
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|(p, a)| p == "podman" && a[1] == "run")
                );
            }
        }
    }

    #[tokio::test]
    async fn reload_failure_restores_unit_and_metadata_and_clears_recovery_journal() {
        let (root, paths, runner, previous) = fixture();
        runner.reload_failures.store(1, Ordering::SeqCst);
        let original_state =
            std::fs::read(root.path().join(".config/pullboard/deployment.json")).unwrap();
        let result = update_with(paths.clone(), &runner, &CancellationToken::new())
            .await
            .unwrap();
        assert!(result.contains("last-good"));
        assert_eq!(std::fs::read_to_string(paths.quadlet()).unwrap(), previous);
        assert_eq!(
            std::fs::read(root.path().join(".config/pullboard/deployment.json")).unwrap(),
            original_state
        );
        assert!(
            !root
                .path()
                .join(".config/pullboard/deployment-pending.json")
                .exists()
        );
    }

    #[tokio::test]
    async fn interrupted_publications_restore_the_last_good_pair_before_an_offline_start() {
        for state_was_published in [false, true] {
            let (root, paths, mut runner, previous) = fixture();
            let state_path = root.path().join(".config/pullboard/deployment.json");
            let old_state = std::fs::read_to_string(&state_path).unwrap();
            let next = previous.replace(&"c".repeat(64), &"d".repeat(64));
            let next_state = String::from_utf8(initial_state(&next, &executable(0))).unwrap();
            let journal = json!({"old_unit":previous,"old_state":old_state,
                "new_unit":next,"new_state":next_state});
            std::fs::write(
                root.path()
                    .join(".config/pullboard/deployment-pending.json"),
                journal.to_string(),
            )
            .unwrap();
            std::fs::write(paths.quadlet(), &next).unwrap();
            if state_was_published {
                std::fs::write(&state_path, &next_state).unwrap();
            }
            runner.offline = true;
            assert!(
                update_with(paths.clone(), &runner, &CancellationToken::new())
                    .await
                    .unwrap()
                    .contains("last-good")
            );
            assert_eq!(std::fs::read_to_string(paths.quadlet()).unwrap(), previous);
            assert_eq!(std::fs::read_to_string(state_path).unwrap(), old_state);
            assert!(
                !root
                    .path()
                    .join(".config/pullboard/deployment-pending.json")
                    .exists()
            );
        }
    }

    #[tokio::test]
    async fn cached_deployment_requires_its_complete_helper_and_cannot_regress_image_time() {
        let (root, paths, mut runner, _) = fixture();
        std::fs::remove_file(root.path().join(".config/pullboard/prepare-ca-bundle.sh")).unwrap();
        runner.offline = true;
        assert!(
            update_with(paths, &runner, &CancellationToken::new())
                .await
                .is_err()
        );

        let (_root, paths, mut runner, _) = fixture();
        update_with(paths.clone(), &runner, &CancellationToken::new())
            .await
            .unwrap();
        let accepted = std::fs::read_to_string(paths.quadlet()).unwrap();
        runner.created = "2025-01-01T00:00:00Z";
        assert!(
            update_with(paths.clone(), &runner, &CancellationToken::new())
                .await
                .unwrap()
                .contains("last-good")
        );
        assert_eq!(std::fs::read_to_string(paths.quadlet()).unwrap(), accepted);
    }

    #[tokio::test]
    async fn local_edits_and_links_are_preserved_and_first_install_cannot_fall_back_to_a_tag() {
        let (_root, paths, runner, previous) = fixture();
        std::fs::write(paths.quadlet(), format!("{previous}# custom\n")).unwrap();
        assert!(
            update_with(paths.clone(), &runner, &CancellationToken::new())
                .await
                .is_err()
        );
        assert!(
            std::fs::read_to_string(paths.quadlet())
                .unwrap()
                .ends_with("# custom\n")
        );
        assert!(runner.calls.lock().unwrap().is_empty());

        let (root, paths, mut runner, _) = fixture();
        let initial = crate::install::render_quadlet(4567, Channel::Nightly).unwrap();
        std::fs::write(paths.quadlet(), &initial).unwrap();
        std::fs::write(
            root.path().join(".config/pullboard/deployment.json"),
            initial_state(&initial, &executable(0)),
        )
        .unwrap();
        runner.offline = true;
        assert!(
            update_with(paths, &runner, &CancellationToken::new())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn bounded_host_processes_do_not_expose_excess_output_and_cancellation() {
        let result = Host
            .run(
                "/usr/bin/head",
                &args(&["-c", "100", "/dev/zero"]),
                10,
                None,
                &CancellationToken::new(),
            )
            .await;
        assert!(result.is_err());
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(
            Host.run("/usr/bin/sleep", &args(&["30"]), 10, None, &cancel)
                .await
                .is_err()
        );
    }
}
