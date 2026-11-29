//! Display-only test and mock classification, ported from T3's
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

pub fn is_test_or_mock(path: &[u8]) -> bool {
    // Classification never rewrites the original path used for Git or reveal.
    let path = String::from_utf8_lossy(path);
    let mut parts = path.rsplit(['/', '\\']);
    let name = parts.next().unwrap_or_default();
    let dirs: Vec<_> = parts.map(str::to_lowercase).collect();
    let in_dir = |names: &[&str]| dirs.iter().any(|dir| names.contains(&dir.as_str()));
    if GENERATED_FILES.contains(&name.to_lowercase().as_str())
        || GENERATED_NAME.is_match(name)
        || in_dir(GENERATED_DIRS)
    {
        return false;
    }
    MOCK_NAME.is_match(name)
        || in_dir(MOCK_DIRS)
        || TEST_NAME.is_match(&name.to_ascii_lowercase())
        || CLASS_TEST_NAME.is_match(name)
        || in_dir(TEST_DIRS)
}

#[cfg(test)]
mod tests {
    use super::*;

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
