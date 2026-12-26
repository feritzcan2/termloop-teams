//! The files a setup looks at, as the repository has them. All of it is
//! untrusted: only names from the lists here and folders with plain names are
//! read at all, and only allowlisted SDK names reach the runner.

use termloop_gitio::TreeFileLimits;

/// The root and two folders below it.
pub(crate) const FILE_LIMITS: TreeFileLimits = TreeFileLimits {
    depth: 2,
    folders: 200,
    files: 150,
    file_bytes: 4 * 1024 * 1024,
};
const SOURCE_FILE_MAX_BYTES: usize = 1_024 * 1_024;
const NAME_MAX_BYTES: usize = 90;

const WANTED: [&str; 50] = [
    "package.json",
    ".nvmrc",
    ".node-version",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "rust-toolchain",
    "rust-toolchain.toml",
    "Cargo.toml",
    "Cargo.lock",
    ".python-version",
    "pyproject.toml",
    "requirements.txt",
    "uv.lock",
    "poetry.lock",
    "Pipfile",
    "go.mod",
    "global.json",
    "Directory.Build.props",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradle-wrapper.properties",
    "Gemfile",
    "composer.json",
    "mix.exs",
    "Package.swift",
    "pubspec.yaml",
    "build.sbt",
    "deno.json",
    "deno.jsonc",
    "CMakeLists.txt",
    "stack.yaml",
    "build.zig",
    "Podfile",
    "dune-project",
    "project.clj",
    "rebar.config",
    "Project.toml",
    "shard.yml",
    // Only to see whether tests need Docker.
    "Directory.Packages.props",
    "libs.versions.toml",
    "requirements-dev.txt",
    "requirements-test.txt",
    "Dockerfile",
];
/// Never a part of the Project that has to be built.
const NOT_ENTERED: [&str; 12] = [
    "node_modules",
    "vendor",
    "third_party",
    "target",
    "dist",
    "build",
    "out",
    "bin",
    "obj",
    "testdata",
    "fixtures",
    "examples",
];

pub(crate) fn wants(name: &str) -> bool {
    WANTED.contains(&name)
        || termloop_teams_registry::named::wants(name)
        || (is_dotnet_file(name) && plain(name))
}

pub(crate) fn enters(name: &str) -> bool {
    termloop_teams_registry::named::enters(name) || (plain(name) && !NOT_ENTERED.contains(&name))
}

/// How much of a repository is the Project's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceSize {
    pub(crate) packages: usize,
    pub(crate) crates: usize,
    pub(crate) modules: usize,
    pub(crate) source_bytes: u64,
    /// Files that are more than a document or a picture.
    pub(crate) working_files: usize,
}

impl SourceSize {
    /// Counts one file, unless it is no part of what is built or too large to
    /// be written by a person.
    pub(crate) fn add(&mut self, path: &str, bytes: usize) {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        self.working_files += usize::from(!is_document(folder, name));
        if folder
            .split('/')
            .any(|folder| NOT_ENTERED.contains(&folder))
        {
            return;
        }
        match name {
            "package.json" | "pyproject.toml" => self.packages += 1,
            "Cargo.toml" => self.crates += 1,
            "go.mod" | "pom.xml" | "build.gradle" | "build.gradle.kts" => self.modules += 1,
            _ if is_dotnet_project(name) => self.modules += 1,
            _ => {}
        }
        if bytes <= SOURCE_FILE_MAX_BYTES {
            self.source_bytes += bytes as u64;
        }
    }
}

/// Whether nothing is ever built of this file: a document, a picture, a list of
/// what Git ignores, or the settings of the place that hosts the repository.
fn is_document(folder: &str, name: &str) -> bool {
    const ENDINGS: [&str; 24] = [
        "adoc",
        "asciidoc",
        "bmp",
        "csv",
        "docx",
        "editorconfig",
        "gif",
        "gitattributes",
        "gitignore",
        "gitkeep",
        "ico",
        "jpeg",
        "jpg",
        "markdown",
        "md",
        "odt",
        "org",
        "pdf",
        "png",
        "rst",
        "svg",
        "tsv",
        "txt",
        "webp",
    ];
    const NAMES: [&str; 11] = [
        "AUTHORS",
        "CHANGELOG",
        "CODEOWNERS",
        "CONTRIBUTING",
        "CONTRIBUTORS",
        "COPYING",
        "LICENCE",
        "LICENSE",
        "NOTICE",
        "README",
        "UNLICENSE",
    ];
    let is_known = match name.rsplit_once('.') {
        // One a tool reads its instructions from.
        _ if matches!(name, "CMakeLists.txt" | "requirements.txt") => false,
        Some((_, ending)) => ENDINGS.contains(&ending.to_ascii_lowercase().as_str()),
        None => NAMES.contains(&name),
    };
    is_known
        || folder
            .split('/')
            .next()
            .is_some_and(|top| matches!(top, ".github" | ".gitlab"))
}

/// Whether leaving this folder out is worth saying: only its name is why.
pub(crate) fn is_left_out(name: &str) -> bool {
    !plain(name) && !name.starts_with('.')
}

pub(super) fn is_solution(name: &str) -> bool {
    name.ends_with(".sln") || name.ends_with(".slnx")
}

pub(in crate::runtime::playbook_evaluation) fn is_dotnet_project(name: &str) -> bool {
    name.ends_with(".csproj") || name.ends_with(".fsproj")
}

pub(super) fn is_dotnet_file(name: &str) -> bool {
    is_solution(name) || is_dotnet_project(name)
}

/// It becomes a word of a shell command in a container, so it can be nothing
/// but one: letters, digits, and `._-` after the first.
fn plain(name: &str) -> bool {
    name.len() <= NAME_MAX_BYTES
        && name.starts_with(|first: char| first.is_ascii_alphanumeric() || first == '_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}
