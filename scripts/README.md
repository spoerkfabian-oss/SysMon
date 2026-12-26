# Scripts

- `check.sh`: runs the same checks as CI. Must pass before every commit.
- `news.sh [TAG]`: writes the notes of a release, with the news that `NEWS.md` has got since the release
  before. The workflow "Installers" calls it.
- `test-update.sh OLD.deb NEW.deb`: plays through an update with a fake password window. Installs
  SysMon on the system, so only for containers and CI.
