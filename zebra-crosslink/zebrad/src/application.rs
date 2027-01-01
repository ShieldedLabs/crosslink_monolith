//! Zebrad Abscissa Application
//!
//! This is the code that starts `zebrad`, and launches its tasks and services.
//! See [the crate docs](crate) and [the start docs](crate::commands::start) for more details.

use std::{env, fmt::Write as _, io::Write as _, process, sync::Arc};

use abscissa_core::{
    application,
    config::CfgCell,
    terminal::{component::Terminal, stderr, stdout, ColorChoice},
    Application, Component, Configurable, FrameworkError, Shutdown, StandardPaths,
};
use semver::{BuildMetadata, Version};

use tokio::sync::watch;
use zebra_network::constants::PORT_IN_USE_ERROR;
use zebra_state::{
    constants::LOCK_FILE_ERROR, state_database_format_version_in_code,
    state_database_format_version_on_disk,
};

use crate::{
    commands::EntryPoint,
    components::{
        sync::end_of_support::EOS_PANIC_MESSAGE_HEADER,
        tracing::{json_panic_line, LogFormat, Tracing},
    },
    config::ZebradConfig,
};

/// See <https://docs.rs/abscissa_core/latest/src/abscissa_core/application/exit.rs.html#7-10>
/// Print a fatal error message and exit
fn fatal_error(app_name: String, err: &dyn std::error::Error) -> ! {
    let _ = zebra_logging::write_diagnostic(
        std::io::stderr(),
        tracing::Level::ERROR,
        "node.fatal",
        &format!("{app_name} fatal error: {err}"),
    );
    process::exit(1)
}

/// Application state, initialized once before the command runs.
///
/// Abscissa's AppCell can only be initialized by its run(), which exits the
/// process on the command thread. This cell lets the main thread own final exit
/// after both the command and GUI have finished.
pub struct ZebradAppCell(std::sync::OnceLock<ZebradApp>);

impl ZebradAppCell {
    fn set_once(&self, app: ZebradApp) {
        assert!(self.0.set(app).is_ok(), "application can only be initialized once");
    }
}

impl std::ops::Deref for ZebradAppCell {
    type Target = ZebradApp;

    fn deref(&self) -> &ZebradApp {
        self.0.get().expect("application initialized before running commands")
    }
}

/// The running application.
pub static APPLICATION: ZebradAppCell = ZebradAppCell(std::sync::OnceLock::new());

/// Carry a root-task error to final exit on the main thread, after worker cleanup.
pub(crate) static COMMAND_FAILED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

lazy_static::lazy_static! {
    /// The last log event that occurred in the application.
    pub static ref LAST_WARN_ERROR_LOG_SENDER: watch::Sender<Option<(String, tracing::Level, chrono::DateTime<chrono::Utc>)>> = watch::Sender::new(None);
}

/// Returns the `zebrad` version for this build, in SemVer 2.0 format.
///
/// Includes `git describe` build metatata if available:
/// - the number of commits since the last version tag, and
/// - the git commit.
///
/// Otherwise, includes the git commit alone if it is known, such as in Docker images, which are
/// built without `.git`.
///
/// For details, see <https://semver.org/>
pub fn build_version() -> Version {
    // CARGO_PKG_VERSION is always a valid SemVer 2.0 version.
    const CARGO_PKG_VERSION: &str = env!("CARGO_PKG_VERSION");

    // We're using the same library as cargo uses internally, so this is guaranteed.
    let fallback_version = CARGO_PKG_VERSION.parse().unwrap_or_else(|error| {
        panic!(
            "unexpected invalid CARGO_PKG_VERSION: {error:?} in {CARGO_PKG_VERSION:?}, \
             should have been checked by cargo"
        )
    });

    with_git_commit(
        vergen_build_version().unwrap_or(fallback_version),
        ZebradApp::git_commit(),
    )
}

/// Adds `git.<git_commit>` build metadata to `version`, if it has no build metadata.
fn with_git_commit(mut version: Version, git_commit: Option<&str>) -> Version {
    if version.build.is_empty() {
        if let Some(build) =
            git_commit.and_then(|commit| BuildMetadata::new(&format!("git.{commit}")).ok())
        {
            version.build = build;
        }
    }

    version
}

/// Returns the `zebrad` version from this build, if available from `vergen`.
fn vergen_build_version() -> Option<Version> {
    // VERGEN_GIT_DESCRIBE should be in the format:
    // - v1.0.0-rc.9-6-g319b01bb84
    // - v1.0.0-6-g319b01bb84
    // but sometimes it is just a short commit hash. See #6879 for details.
    //
    // Currently it is the output of `git describe --tags --dirty --match='v*.*.*'`,
    // or whatever is specified in zebrad/build.rs.
    const VERGEN_GIT_DESCRIBE: Option<&str> = option_env!("VERGEN_GIT_DESCRIBE");

    // The SemVer 2.0 format is:
    // - 1.0.0-rc.9+6.g319b01bb84
    // - 1.0.0+6.g319b01bb84
    //
    // Or as a pattern:
    // - version: major`.`minor`.`patch
    // - optional pre-release: `-`tag[`.`tag ...]
    // - optional build: `+`tag[`.`tag ...]
    // change the git describe format to the semver 2.0 format
    let vergen_git_describe = VERGEN_GIT_DESCRIBE?;

    // `git describe` uses "dirty" for uncommitted changes,
    // but users won't understand what that means.
    let vergen_git_describe = vergen_git_describe.replace("dirty", "modified");

    // Split using "git describe" separators.
    let mut vergen_git_describe = vergen_git_describe.split('-').peekable();

    // Check the "version core" part.
    let mut version = vergen_git_describe.next()?;

    // strip the leading "v", if present.
    version = version.strip_prefix('v').unwrap_or(version);

    // If the initial version is empty, just a commit hash, or otherwise invalid.
    if Version::parse(version).is_err() {
        return None;
    }

    let mut semver = version.to_string();

    // Check if the next part is a pre-release or build part,
    // but only consume it if it is a pre-release tag.
    let Some(part) = vergen_git_describe.peek() else {
        // No pre-release or build.
        return semver.parse().ok();
    };

    if part.starts_with(char::is_alphabetic) {
        // It's a pre-release tag.
        semver.push('-');
        semver.push_str(part);

        // Consume the pre-release tag to move on to the build tags, if any.
        let _ = vergen_git_describe.next();
    }

    // Check if the next part is a build part.
    let Some(build) = vergen_git_describe.peek() else {
        // No build tags.
        return semver.parse().ok();
    };

    if !build.starts_with(char::is_numeric) {
        // It's not a valid "commit count" build tag from "git describe".
        return None;
    }

    // Append the rest of the build parts with the correct `+` and `.` separators.
    let build_parts: Vec<_> = vergen_git_describe.collect();
    let build_parts = build_parts.join(".");

    semver.push('+');
    semver.push_str(&build_parts);

    semver.parse().ok()
}

/// The Zebra current release version, without any build metadata.
pub fn release_version() -> Version {
    let mut release_version = build_version();

    release_version.build = BuildMetadata::EMPTY;

    release_version
}

/// The User-Agent string provided by the node.
///
/// This must be a valid [BIP 14] user agent.
///
/// [BIP 14]: https://github.com/bitcoin/bips/blob/master/bip-0014.mediawiki
pub fn user_agent() -> String {
    let release_version = release_version();
    format!("/Zebra:{release_version}/")
}

/// Zebrad Application
#[derive(Debug, Default)]
pub struct ZebradApp {
    /// Application configuration.
    config: CfgCell<ZebradConfig>,

    /// Application state.
    state: application::State<Self>,
}

impl ZebradApp {
    /// Initialize and run the command without exiting its thread. The caller
    /// joins node/GUI workers before invoking application shutdown on main.
    pub fn run_command<I, T>(app_cell: &'static ZebradAppCell, args: I)
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        use abscissa_core::{Command, Runnable};
        let command = EntryPoint::parse_args(args);
        let mut app = Self::default();
        app.init(&command).unwrap_or_else(|error| fatal_error(app.name().to_string(), &error));
        app_cell.set_once(app);
        command.run();
    }

    /// Returns the git commit for this build, if available.
    ///
    ///
    /// # Accuracy
    ///
    /// If the user makes changes, but does not commit them, the git commit will
    /// not match the compiled source code.
    pub fn git_commit() -> Option<&'static str> {
        const GIT_COMMIT_GCLOUD: Option<&str> = option_env!("SHORT_SHA");
        const GIT_COMMIT_VERGEN: Option<&str> = option_env!("VERGEN_GIT_SHA");

        GIT_COMMIT_GCLOUD.or(GIT_COMMIT_VERGEN)
    }
}

/// Override for application config for use by crosslink tests.
pub static CROSSLINK_TEST_CONFIG_OVERRIDE: std::sync::Mutex<Option<Arc<ZebradConfig>>> =
    std::sync::Mutex::new(None);

// APE's Rust target is Linux even when it is running on Windows. std::env::current_exe()
// therefore reads /proc/self/exe, which does not exist there. Ask Cosmopolitan instead.
#[cfg(cosmo)]
#[allow(unsafe_code)]
pub(crate) mod cosmo_paths {
    use abscissa_core::path::{AbsPath, AbsPathBuf, ExePath, RootPath, SecretsPath};
    use std::{ffi::CStr, os::unix::ffi::OsStringExt, path::PathBuf};

    unsafe extern "C" {
        fn GetProgramExecutableName() -> *mut std::ffi::c_char;
    }

    #[derive(Debug)]
    pub struct CosmoPaths {
        exe: AbsPathBuf,
        root: AbsPathBuf,
        secrets: Option<AbsPathBuf>,
    }

    impl Default for CosmoPaths {
        fn default() -> Self {
            let name = unsafe { GetProgramExecutableName() };
            assert!(!name.is_null(), "Cosmopolitan did not provide the executable path");
            // The runtime owns a NUL-terminated pathname valid for the life of the process.
            let name = unsafe { CStr::from_ptr(name) }.to_bytes().to_vec();
            let name = PathBuf::from(std::ffi::OsString::from_vec(name));
            let exe = AbsPathBuf::canonicalize(name)
                .expect("Cosmopolitan's executable path must resolve to the running program");
            let root = exe.parent().expect("the executable must have a parent directory");
            let secrets = root.join("secrets").ok();
            Self { exe, root, secrets }
        }
    }

    impl ExePath for CosmoPaths {
        fn exe(&self) -> &AbsPath { self.exe.as_ref() }
    }

    impl RootPath for CosmoPaths {
        fn root(&self) -> &AbsPath { self.root.as_ref() }
    }

    impl SecretsPath for CosmoPaths {
        fn secrets(&self) -> &AbsPath {
            self.secrets.as_ref().expect("secrets directory does not exist").as_ref()
        }
    }
}

impl Application for ZebradApp {
    /// Entrypoint command for this application.
    type Cmd = EntryPoint;

    /// Application configuration.
    type Cfg = ZebradConfig;

    /// Paths to resources within the application.
    #[cfg(not(cosmo))]
    type Paths = StandardPaths;
    #[cfg(cosmo)]
    type Paths = cosmo_paths::CosmoPaths;

    /// Accessor for application configuration.
    fn config(&self) -> Arc<ZebradConfig> {
        CROSSLINK_TEST_CONFIG_OVERRIDE
            .lock()
            .unwrap()
            .as_ref()
            .cloned()
            .unwrap_or_else(|| {
                // NORMAL OPERATION CROSSLINK CONFIG OVERRIDES
                self.config.read()
            })
    }

    /// Borrow the application state immutably.
    fn state(&self) -> &application::State<Self> {
        &self.state
    }

    /// Returns the framework components used by this application.
    fn framework_components(
        &mut self,
        _command: &Self::Cmd,
    ) -> Result<Vec<Box<dyn Component<Self>>>, FrameworkError> {
        // TODO: Open a PR in abscissa to add a TerminalBuilder for opting out
        //       of the `color_eyre::install` part of `Terminal::new` without
        //       ColorChoice::Never?

        // The tracing component writes directly to its configured output.
        //
        // Note: It's important to use `ColorChoice::Never` here to avoid panicking in
        //       `register_components()` below if `color_eyre::install()` is called
        //       after `color_spantrace` has been initialized.
        let terminal = Terminal::new(ColorChoice::Never);

        Ok(vec![Box::new(terminal)])
    }

    /// Register all components used by this application.
    ///
    /// If you would like to add additional components to your application
    /// beyond the default ones provided by the framework, this is the place
    /// to do so.
    #[allow(clippy::print_stderr)]
    #[allow(clippy::unwrap_in_result)]
    fn register_components(&mut self, command: &Self::Cmd) -> Result<(), FrameworkError> {
        use crate::components::{
            metrics::MetricsEndpoint, tokio::TokioComponent, tracing::TracingEndpoint,
        };

        let mut components = self.framework_components(command)?;

        // Load config *after* framework components so that we can
        // report an error to the terminal if it occurs (unless used with a command that doesn't need the config).
        let config = match ZebradConfig::load(command.config_path()) {
            Ok(config) => config,
            // Ignore errors loading the config for some commands.
            Err(_e) if command.cmd().should_ignore_load_config_error() => Default::default(),
            Err(e) => {
                let _ = zebra_logging::write_diagnostic(
                    std::io::stderr(),
                    tracing::Level::ERROR,
                    "config.load_failed",
                    &format!(
                        "Zebra could not load the provided configuration file and/or environment variables: {e}. \
                         Run `zebrad generate` to compare the current format with your config."
                    ),
                );
                // Convert config::ConfigError to FrameworkError using a generic IO error
                let io_error = std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Configuration error: {}", e),
                );
                return Err(FrameworkError::from(io_error));
            }
        };

        let config = command.process_config(config)?;

        let theme = if config.tracing.use_color_stdout_and_stderr() {
            color_eyre::config::Theme::dark()
        } else {
            color_eyre::config::Theme::new()
        };

        // collect the common metadata for the issue URL and panic report,
        // skipping any env vars that aren't present

        // reads state disk version file, doesn't open RocksDB database
        let disk_db_version =
            match state_database_format_version_on_disk(&config.state, &config.network.network) {
                Ok(Some(version)) => version.to_string(),
                // This "version" is specially formatted to match a relaxed version regex in CI
                Ok(None) => "creating.new.database".to_string(),
                Err(error) => {
                    let mut error = format!("error: {error:?}");
                    error.truncate(100);
                    error
                }
            };

        let app_metadata = [
            // build-time constant: cargo or git tag + short commit
            ("version", build_version().to_string()),
            // config
            ("Zcash network", config.network.network.to_string()),
            // code constant
            (
                "running state version",
                state_database_format_version_in_code().to_string(),
            ),
            // state disk file, doesn't open database
            ("initial disk state version", disk_db_version.clone()),
            // build-time constant
            ("features", option_env!("VERGEN_CARGO_FEATURES").unwrap_or("unknown").to_string()),
        ];

        // git env vars can be skipped if there is no `.git` during the
        // build, so they must all be optional
        let git_metadata: &[(_, Option<_>)] = &[
            ("branch", option_env!("VERGEN_GIT_BRANCH")),
            ("git commit", Self::git_commit()),
            (
                "commit timestamp",
                option_env!("VERGEN_GIT_COMMIT_TIMESTAMP"),
            ),
        ];
        // skip missing metadata
        let git_metadata: Vec<(_, String)> = git_metadata
            .iter()
            .filter_map(|(k, v)| Some((k, (*v)?)))
            .map(|(k, v)| (*k, v.to_string()))
            .collect();

        let build_metadata: Vec<_> = [
            ("target triple", option_env!("VERGEN_CARGO_TARGET_TRIPLE").unwrap_or("unknown")),
            ("rust compiler", option_env!("VERGEN_RUSTC_SEMVER").unwrap_or("unknown")),
            ("rust release date", option_env!("VERGEN_RUSTC_COMMIT_DATE").unwrap_or("unknown")),
            ("optimization level", option_env!("VERGEN_CARGO_OPT_LEVEL").unwrap_or("unknown")),
            ("debug checks", option_env!("VERGEN_CARGO_DEBUG").unwrap_or("unknown")),
        ]
        .iter()
        .map(|(k, v)| (*k, v.to_string()))
        .collect();

        let panic_metadata: Vec<_> = app_metadata
            .iter()
            .chain(git_metadata.iter())
            .chain(build_metadata.iter())
            .collect();

        let mut builder = color_eyre::config::HookBuilder::default();
        let mut metadata_section = "Diagnostic metadata:".to_string();
        for (k, v) in panic_metadata {
            builder = builder.add_issue_metadata(k, v.clone());
            write!(&mut metadata_section, "\n{k}: {v}")
                .expect("unexpected failure writing to string");
        }

        builder = builder
            .theme(theme)
            .panic_section(metadata_section)
            .issue_url(concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new"))
            .issue_filter(|kind| match kind {
                color_eyre::ErrorKind::NonRecoverable(error) => {
                    let error_str = match error.downcast_ref::<String>() {
                        Some(as_string) => as_string,
                        None => return true,
                    };
                    // listener port conflicts
                    if PORT_IN_USE_ERROR.is_match(error_str) {
                        return false;
                    }
                    // RocksDB lock file conflicts
                    if LOCK_FILE_ERROR.is_match(error_str) {
                        return false;
                    }
                    // Don't ask users to report old version panics.
                    if error_str.to_string().contains(EOS_PANIC_MESSAGE_HEADER) {
                        return false;
                    }
                    true
                }
                color_eyre::ErrorKind::Recoverable(error) => {
                    // Type checks should be faster than string conversions.
                    //
                    // Don't ask users to create bug reports for timeouts, peer errors, RPC
                    // credential configuration errors, or stored blocks that a shielded pool
                    // freeze rejects.
                    if error.is::<tower::timeout::error::Elapsed>()
                        || error.is::<tokio::time::error::Elapsed>()
                        || error.is::<zebra_network::PeerError>()
                        || error.is::<zebra_network::SharedPeerError>()
                        || error.is::<zebra_network::HandshakeError>()
                        || error.is::<zebra_rpc::config::rpc::StaticCredentialsError>()
                        || error.is::<zebra_state::FrozenShieldedPoolBlockError>()
                    {
                        return false;
                    }

                    // Don't ask users to create bug reports for known timeouts, duplicate blocks,
                    // full disks, or updated binaries.
                    let error_str = error.to_string();
                    !error_str.contains("timed out")
                        && !error_str.contains("duplicate hash")
                        && !error_str.contains("No space left on device")
                        // abscissa panics like this when the running zebrad binary has been updated
                        && !error_str.contains("error canonicalizing application path")
                }
            });

        // This MUST happen after `Terminal::new` to ensure our preferred panic
        // handler is the last one installed
        let (panic_hook, eyre_hook) = builder.into_hooks();
        eyre_hook.install().expect("eyre_hook.install() error");

        // The Sentry default config pulls in the DSN from the `SENTRY_DSN`
        // environment variable.
        let uses_sentry = env::var_os("SENTRY_DSN").is_some();
        let json_logs = config.tracing.log_format == LogFormat::Json;

        #[cfg(feature = "sentry")]
        if uses_sentry {
            crate::sentry::init(&config.network.network);
        }

        // Otherwise, the default panic hook prints the panic.
        if uses_sentry || json_logs {
            install_panic_hook(panic_hook, uses_sentry, json_logs);
        }

        // Apply the configured number of threads to the thread pool.
        //
        // TODO:
        // - set rayon panic handler to a function that takes `Box<dyn Any + Send + 'static>`,
        //   which forwards to sentry. If possible, use eyre's panic report for formatting.
        // - do we also need to call this code in `zebra_consensus::init()`,
        //   when that crate is being used by itself?
        // Crosslink can process signing images larger than the default worker stack.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(config.sync.parallel_cpu_threads)
            .thread_name(|thread_index| format!("rayon {thread_index}"))
            .stack_size(16 * 1024 * 1024)
            .build_global();
        // Block and signature preparation can use Rayon before the node boots. Rayon returns
        // GlobalPoolAlreadyInitialized in that case; the existing pool remains usable.
        // A failed worker spawn has an underlying I/O error and is still fatal.
        let rayon_pool_reused = pool.is_err();
        if let Err(error) = pool {
            if std::error::Error::source(&error).is_some() {
                panic!("unable to initialize rayon thread pool: {error}");
            }
        }

        let default_filter = command.cmd().default_tracing_filter(command.verbose);
        let is_server = command.cmd().is_server();

        // Ignore the configured tracing filter for short-lived utility commands
        let mut tracing_config = config.tracing.clone();
        let metrics_config = config.metrics.clone();
        if is_server {
            // Override the default tracing filter based on the command-line verbosity.
            tracing_config.filter = tracing_config
                .filter
                .clone()
                .or_else(|| Some(default_filter.to_owned()));
        } else {
            // Don't apply the configured filter for short-lived commands.
            tracing_config.filter = Some(default_filter.to_owned());
            tracing_config.flamegraph = None;
        }
        components.push(Box::new(Tracing::new(
            &config.network.network,
            tracing_config,
            command.cmd().uses_intro(),
        )?));

        // Log git metadata and platform info when zebrad starts up
        if is_server {
            info!(
                name: "node.started",
                version = %build_version(),
                network = %config.network.network,
                commit = Self::git_commit(),
                state_version = %state_database_format_version_in_code(),
                disk_version = %disk_db_version,
                "Starting zebrad",
            );
            debug!(
                name: "node.build",
                features = option_env!("VERGEN_CARGO_FEATURES"),
                branch = option_env!("VERGEN_GIT_BRANCH"),
                commit_timestamp = option_env!("VERGEN_GIT_COMMIT_TIMESTAMP"),
                target_triple = option_env!("VERGEN_CARGO_TARGET_TRIPLE"),
                rust_version = option_env!("VERGEN_RUSTC_SEMVER"),
                rust_release_date = option_env!("VERGEN_RUSTC_COMMIT_DATE"),
                optimization = option_env!("VERGEN_CARGO_OPT_LEVEL"),
                debug_checks = option_env!("VERGEN_CARGO_DEBUG"),
            );

            if let Some(path) = command.config_path() {
                info!(name: "config.loaded", path = %path.display(), "Using config file");
            } else {
                let path = crate::commands::default_config_path().unwrap_or_default();
                info!(name: "config.default", path = %path.display(), "No config file found, using default configuration");
            }

            // Explicitly log the configured miner address so CI can assert env override
            if let Some(miner_address) = &config.mining.miner_address {
                info!(%miner_address, "configured miner address");
            }
        }

        // Activate the global span, so it's visible when we load the other
        // components. Space is at a premium here, so we use an empty message,
        // short commit hash, and the unique part of the network name.
        let net = config.network.network.to_string();
        let net = match net.as_str() {
            default_net_name @ ("Testnet" | "Mainnet") => &default_net_name[..4],
            other_net_name => other_net_name,
        };
        let global_span = if let Some(git_commit) = ZebradApp::git_commit() {
            error_span!("", zebrad = git_commit, net)
        } else {
            error_span!("", net)
        };

        let global_guard = global_span.enter();
        // leak the global span, to make sure it stays active
        std::mem::forget(global_guard);

        tracing::info!(
            num_threads = rayon::current_num_threads(),
            rayon_pool_reused,
            "rayon thread pool ready for CPU-bound tasks",
        );

        // Launch network and async endpoints only for long-running commands.
        if is_server {
            components.push(Box::new(TokioComponent::new()?));
            components.push(Box::new(TracingEndpoint::new(&config)?));
            components.push(Box::new(MetricsEndpoint::new(&metrics_config)?));
        }

        self.state.components_mut().register(components)?;

        // Fire callback to signal state in the application lifecycle
        self.after_config(config)
    }

    /// Load this application's configuration and initialize its components.
    #[allow(clippy::unwrap_in_result)]
    fn init(&mut self, command: &Self::Cmd) -> Result<(), FrameworkError> {
        // Create and register components with the application.
        // We do this first to calculate a proper dependency ordering before
        // application configuration is processed
        self.register_components(command)
    }

    /// Post-configuration lifecycle callback.
    ///
    /// Called regardless of whether config is loaded to indicate this is the
    /// time in app lifecycle when configuration would be loaded if
    /// possible.
    fn after_config(&mut self, config: Self::Cfg) -> Result<(), FrameworkError> {
        // Configure components
        self.state.components_mut().after_config(&config)?;
        self.config.set_once(config);

        Ok(())
    }

    fn shutdown(&self, shutdown: Shutdown) -> ! {
        // Some OSes require a flush to send all output to the terminal.
        // zebrad's logging uses Abscissa, so we flush its streams.
        //
        // TODO:
        // - if this doesn't work, send an empty line as well
        // - move this code to the tracing component's `before_shutdown()`
        let _ = stdout().lock().flush();
        let _ = stderr().lock().flush();

        let shutdown_result = self.state().components().shutdown(self, shutdown);

        #[cfg(feature = "sentry")]
        {
            let status = match shutdown {
                Shutdown::Graceful => sentry::protocol::SessionStatus::Exited,
                Shutdown::Forced | Shutdown::Crash => sentry::protocol::SessionStatus::Crashed,
            };

            if !crate::sentry::end(status) {
                warn!("unable to flush sentry events during shutdown");
            }
        }

        self.state()
            .components_mut()
            .get_downcast_mut::<Tracing>()
            .map(Tracing::shutdown);

        if let Err(e) = shutdown_result {
            let app_name = self.name().to_string();
            fatal_error(app_name, &e);
        }

        match shutdown {
            Shutdown::Graceful => process::exit(0),
            Shutdown::Forced => process::exit(1),
            Shutdown::Crash => process::exit(2),
        }
    }
}

/// Runs `node`, the node's whole life, on a thread of its own and waits for it.
///
/// Abscissa's default run() exits on the command thread. Join it first: Cosmopolitan runs
/// pthread TLS destructors before C++ atexit handlers, and RocksDB's atexit handler would
/// otherwise free its already-freed TLS data again. Keep DB work off final-exit main.
///
/// Once Zebra is asked to stop, its shutdown drain gets a bounded grace period, then the
/// process leaves regardless: a wedged task must never keep it alive.
pub fn run_node(node: impl FnOnce() + Send + 'static) {
    std::thread::spawn(|| {
        while !zebra_chain::shutdown::is_shutting_down() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        std::thread::sleep(std::time::Duration::from_secs(20));
        let _ = zebra_logging::write_diagnostic(
            std::io::stderr().lock(), tracing::Level::ERROR, "shutdown.timeout",
            "Zebra did not shut down within 20s; exiting anyway",
        );
        std::process::exit(0);
    });
    // Restoring a large Crosslink signing image can exceed the platform's default
    // thread stack. The command thread owns the whole node life, so give it room
    // for the restore path rather than depending on RUST_MIN_STACK in the caller.
    std::thread::Builder::new()
        .name("zebrad-node".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(node)
        .expect("could not start node thread")
        .join()
        .expect("node thread panicked");
}

/// Boot the given application, parsing subcommand and options from
/// command-line arguments, and terminating when complete.
// <https://docs.rs/abscissa_core/0.7.0/src/abscissa_core/application.rs.html#174-178>
pub fn boot(app_cell: &'static ZebradAppCell) -> ! {
    let args = EntryPoint::process_cli_args(env::args_os().collect()).unwrap_or_else(|err| err.exit());

    use clap::Parser;

    // `process_cli_args` already exited on unparseable args, and always appends the subcommand.
    let is_start = EntryPoint::try_parse_from(&args)
        .map(|entry_point| matches!(entry_point.cmd, Some(crate::commands::ZebradCmd::Start(_))))
        .unwrap_or(false);

    let run_command = move || ZebradApp::run_command(app_cell, args);
    if is_start {
        run_node(run_command);
    } else {
        std::thread::spawn(run_command).join().expect("command thread panicked");
    }

    let shutdown = if COMMAND_FAILED.load(std::sync::atomic::Ordering::SeqCst)
        || crate::crosslink::chain_prefix::CHAIN_IMPORT_FAILED.load(std::sync::atomic::Ordering::SeqCst)
    {
        Shutdown::Forced
    } else {
        Shutdown::Graceful
    };
    app_cell.shutdown(shutdown);
}

/// Installs a panic hook that writes the panic to standard error, as one JSON line with JSON
/// logs, and sends it to Sentry when Sentry is enabled.
///
/// Logs are written by another thread, which doesn't run again after a panic, so the panic is
/// written to standard error directly.
#[allow(clippy::print_stderr)]
fn install_panic_hook(
    panic_hook: color_eyre::config::PanicHook,
    #[cfg_attr(not(feature = "sentry"), allow(unused_variables))] uses_sentry: bool,
    json_logs: bool,
) {
    std::panic::set_hook(Box::new(move |panic_info| {
        let panic_report = panic_hook.panic_report(panic_info);

        if json_logs {
            eprintln!("{}", json_panic_line(panic_info));
        } else {
            eprintln!("{panic_report}");
        }

        #[cfg(feature = "sentry")]
        if uses_sentry {
            let event = crate::sentry::panic_event_from(panic_info, panic_report);
            sentry::capture_event(event);

            if !crate::sentry::end(sentry::protocol::SessionStatus::Crashed) {
                warn!("unable to flush sentry events during panic");
            }
        }
    }));
}

#[cfg(test)]
mod tests {
    use semver::Version;

    use super::with_git_commit;

    #[test]
    fn with_git_commit_adds_commit_without_build_metadata() {
        let version = with_git_commit(Version::new(7, 0, 0), Some("6d1e414"));

        assert_eq!(version.to_string(), "7.0.0+git.6d1e414");
    }

    #[test]
    fn with_git_commit_keeps_git_describe_metadata() {
        let version =
            Version::parse("7.0.0-rc.0+12.g6d1e414").expect("hard-coded version is valid");

        assert_eq!(with_git_commit(version.clone(), Some("6d1e414")), version);
    }

    #[test]
    fn with_git_commit_skips_missing_or_invalid_commits() {
        let version = Version::new(7, 0, 0);

        assert_eq!(with_git_commit(version.clone(), None), version);
        assert_eq!(
            with_git_commit(version.clone(), Some("not a commit")),
            version
        );
    }
}
