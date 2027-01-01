//! Display-only changed-file classification, ported from T3's
//! packages/shared/src/changedFileKind.ts in v0.1.11.
use regex::Regex;
use std::sync::LazyLock;

static GENERATED_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\.generated\.|\.gen\.|\.g\.dart$|\.pb\.go$|_pb2(_grpc)?\.py$|\.pb\.(cc|h)$|\.min\.(js|css)$|\.(js|css)\.map$)").unwrap()
});
static MOCK_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\.snap$|\.(mocks?|fixtures?|stubs?|fakes?)\.[^.]+$|^(mocks?|fixtures?|stubs?|fakes?)([-_.A-Z]|$))").unwrap()
});
static TEST_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\.(test|spec|e2e|eval|stories)\.[^.]+$|_(test|spec)\.[^.]+$|^test_[^\r\n\u{2028}\u{2029}]+\.py$|^conftest\.py$|^(vitest|jest)\.setup\.[^.]+$)").unwrap()
});
static CLASS_TEST_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(Tests?|Spec)\.(java|kt|kts|scala|groovy|cs|php|swift|m)$").unwrap()
});
const GENERATED_FILES: &[&str] = &[
    "bun.lock",
    "bun.lockb",
    "cargo.lock",
    "composer.lock",
    "deno.lock",
    "flake.lock",
    "gemfile.lock",
    "go.sum",
    "gradle.lockfile",
    "mix.lock",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "packages.lock.json",
    "pipfile.lock",
    "pnpm-lock.yaml",
    "podfile.lock",
    "poetry.lock",
    "pubspec.lock",
    "uv.lock",
    "yarn.lock",
];
const GENERATED_DIRS: &[&str] = &["__generated__", "_generated", "generated"];
const MOCK_DIRS: &[&str] = &[
    "__fixtures__",
    "__mocks__",
    "__snapshots__",
    "fakes",
    "fixture",
    "fixtures",
    "mock",
    "mocks",
    "stubs",
    "testdata",
];
const TEST_DIRS: &[&str] = &[
    "__tests__",
    "__test__",
    "cypress",
    "e2e",
    "evals",
    "spec",
    "specs",
    "test",
    "tests",
];

static DOCS_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.(md|mdx|markdown|rst|adoc|txt)$").unwrap());
static NOT_DOCS_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(requirements.*|constraints.*|cmakelists|robots|llms)\.txt$").unwrap()
});

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum Kind {
    Code,
    Tests,
    Mocks,
    Generated,
    Docs,
}
impl Kind {
    pub const ORDER: [Self; 5] = [
        Self::Code,
        Self::Tests,
        Self::Mocks,
        Self::Generated,
        Self::Docs,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Tests => "Tests",
            Self::Mocks => "Mocks",
            Self::Generated => "Generated",
            Self::Docs => "Docs",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Totals {
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Breakdown([Totals; 5]);

impl Breakdown {
    pub fn add(&mut self, path: &[u8], additions: u64, deletions: u64) {
        let group = &mut self.0[classify(path) as usize];
        group.additions = group.additions.saturating_add(additions);
        group.deletions = group.deletions.saturating_add(deletions);
    }

    pub fn rows(&self) -> impl Iterator<Item = (Kind, Totals)> {
        Kind::ORDER.into_iter().filter_map(|kind| {
            let totals = self.0[kind as usize];
            (totals.additions != 0 || totals.deletions != 0).then_some((kind, totals))
        })
    }
}

pub fn is_test_or_mock(path: &[u8]) -> bool {
    matches!(classify(path), Kind::Tests | Kind::Mocks)
}

pub fn classify(path: &[u8]) -> Kind {
    // Classification never rewrites the original path used for Git or reveal.
    let path = String::from_utf8_lossy(path);
    let mut parts = path.rsplit(['/', '\\']);
    let name = parts.next().unwrap_or_default();
    let dirs: Vec<_> = parts.map(str::to_lowercase).collect();
    let in_dir = |names: &[&str]| dirs.iter().any(|dir| names.contains(&dir.as_str()));
    let lower = name.to_ascii_lowercase();
    if GENERATED_FILES.contains(&lower.as_str())
        || GENERATED_NAME.is_match(name)
        || in_dir(GENERATED_DIRS)
    {
        Kind::Generated
    } else if MOCK_NAME.is_match(name) || in_dir(MOCK_DIRS) {
        Kind::Mocks
    } else if TEST_NAME.is_match(&lower) || CLASS_TEST_NAME.is_match(name) || in_dir(TEST_DIRS) {
        Kind::Tests
    } else if DOCS_NAME.is_match(&lower) && !NOT_DOCS_NAME.is_match(&lower) {
        Kind::Docs
    } else {
        Kind::Code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_uses_reference_precedence_and_keeps_code_input_out_of_docs() {
        let mut file_kinds = Breakdown::default();
        for (path, kind) in [
            ("src/lib.rs", Kind::Code),
            ("tests/README.md", Kind::Tests),
            ("tests/fixtures/readme.md", Kind::Mocks),
            ("tests/fixtures/_generated/a.rs", Kind::Generated),
            ("Notes.MARKDOWN", Kind::Docs),
            ("docs/requirements-dev.txt", Kind::Code),
            ("robots.TXT", Kind::Code),
            ("README.md", Kind::Docs),
        ] {
            assert_eq!(classify(path.as_bytes()), kind, "{path}");
            file_kinds.add(path.as_bytes(), 1, 2);
        }
        assert_eq!(
            file_kinds
                .rows()
                .map(|(kind, values)| (kind, values.additions, values.deletions))
                .collect::<Vec<_>>(),
            [
                (Kind::Code, 3, 6),
                (Kind::Tests, 1, 2),
                (Kind::Mocks, 1, 2),
                (Kind::Generated, 1, 2),
                (Kind::Docs, 2, 4)
            ]
        );
        assert_eq!(Breakdown::default().rows().count(), 0);
    }

    #[test]
    fn uses_upstream_test_and_mock_names_without_hiding_generated_or_ordinary_files() {
        for name in [
            "test/fixtures/pr.json",
            "src/agent.eval.ts",
            "evals/title-generation.ts",
            "src/Button.stories.tsx",
            "src/Button.stories.svelte",
            "src\\Button.STORIES.TSX",
            "__mocks__/Button.stories.tsx",
            "tests/README.md",
            "src/FooTest.java",
            "lib/unit_test.go",
            "src/JEST.setup.ts",
            "fixtures/opaque-item",
            "src/lib.fixture.ts",
            "src/foo.snap",
        ] {
            assert!(is_test_or_mock(name.as_bytes()), "expected {name}");
        }
        for name in [
            "src/contest.py",
            "pnpm-lock.yaml",
            "convex/_generated/api.d.ts",
            "src/Button.stories.generated.ts",
            "src/stories.ts",
            "src/stories/Button.tsx",
            ".storybook/main.ts",
            "README.md",
            "src/Latest.java",
            "tests/Cargo.lock",
            "tests/assets.min.css",
            "src/mockup.ts",
            "src/test_\nname.py",
        ] {
            assert!(!is_test_or_mock(name.as_bytes()), "unexpected {name}");
        }
    }
}
