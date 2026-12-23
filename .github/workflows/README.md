# Workflows

- `ci.yml`: formatter, linter and all tests on every push.
- `installers.yml`: on every push to `main` with more than documentation. Builds the packages, plays
  through an update and publishes the release `build-<n>`. The five newest releases stay.
