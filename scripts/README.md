# Scripts

- `check.sh`: runs the same checks as CI. Must pass before every commit.
- `test-update.sh OLD.deb NEW.deb`: plays through an update with a fake password window. Installs
  SysMon on the system, so only for containers and CI.
