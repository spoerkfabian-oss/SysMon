# Workflows

- `ci.yml`: formatter, linter and all tests on every push. The installer workflow follows in phase 4.
- `test-build.yml`: only by hand (Actions, "Test build", "Run workflow"). Publishes the program as a
  pre-release `test-<n>`, so that the owner can try it before there are installers.
