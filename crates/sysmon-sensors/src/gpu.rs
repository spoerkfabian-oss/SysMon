//! Graphics cards of AMD and Intel, as far as their drivers tell without root.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::parse;
use crate::power::{Access, Sparing};
use crate::reader::{Roots, file_name, folders, read_number, read_text};
use crate::snapshot::{Gpu, GpuId, GpuMaker, Sensor, SensorKind};

/// Reads the cards and remembers what is needed for the next time.
#[derive(Default)]
pub(crate) struct Gpus {
    /// The last values, for cards that must not be asked all the time.
    held: HashMap<GpuId, Gpu>,
    names: HashMap<GpuId, Option<String>>,
    /// Energy used so far in millionths of a joule, when that was and which file said it.
    energy: HashMap<GpuId, (Duration, i64, &'static str)>,
}

impl Gpus {
    /// After this, the next sample has no power that is calculated from energy.
    pub(crate) fn forget_energy(&mut self) {
        self.energy.clear();
    }

    /// `sensors` are the values of this sample, so that nothing is read twice.
    pub(crate) fn read(
        &mut self,
        roots: &Roots,
        sparing: &mut Sparing,
        sensors: &[Sensor],
        now: Duration,
    ) -> Vec<Gpu> {
        let mut gpus = Vec::new();
        for card in folders(&roots.sys.join("class/drm")) {
            // `card0-HDMI-A-1` and so on are the connectors of `card0`.
            let name = file_name(&card);
            let number = name.strip_prefix("card").map(str::parse::<u32>);
            if !matches!(number, Some(Ok(_))) {
                continue;
            }
            let Ok(device) = card.join("device").canonicalize() else {
                continue;
            };
            let vendor = read_text(&device.join("vendor"));
            let maker = match vendor.as_deref() {
                Some("0x1002") => GpuMaker::Amd,
                Some("0x8086") => GpuMaker::Intel,
                _ => continue,
            };
            let Some(id) = GpuId::parse(&file_name(&device)) else {
                continue;
            };
            let name = self.names.entry(id).or_insert_with(|| {
                let list = fs::read(&roots.pci_ids).ok()?;
                let product = read_text(&device.join("device"))?;
                parse::pci_name(&String::from_utf8_lossy(&list), &vendor?, &product)
            });
            let empty = Gpu {
                id,
                maker,
                name: name.clone(),
                ..Gpu::default()
            };
            let gpu = match (sparing.access(&device), self.held.get(&id)) {
                (Access::Asleep, _) => {
                    self.energy.remove(&id);
                    Gpu {
                        asleep: true,
                        ..empty
                    }
                }
                (Access::Hold, Some(held)) => held.clone(),
                (Access::Hold, None) => empty,
                (Access::Read, _) => self.values(empty, &card, &device, sensors, now),
            };
            self.held.insert(id, gpu.clone());
            gpus.push(gpu);
        }
        gpus
    }

    fn values(
        &mut self,
        gpu: Gpu,
        card: &Path,
        device: &Path,
        sensors: &[Sensor],
        now: Duration,
    ) -> Gpu {
        let number = |file: &str| read_number(&device.join(file));
        let bytes = |file: &str| number(file).and_then(|value| u64::try_from(value).ok());
        let place = format!("{}/", device.to_string_lossy());
        let own = || {
            sensors
                .iter()
                .filter(|sensor| sensor.id.0.starts_with(&place))
        };
        let of_kind = |kind| own().find(move |sensor| sensor.kind == kind);
        let labelled = |label: &str| {
            own().find(|sensor| sensor.kind == SensorKind::Temperature && sensor.label == label)
        };
        // Cards can have several; this one stands for the whole chip.
        let temperature = labelled("edge")
            .or_else(|| labelled("pkg"))
            .or_else(|| of_kind(SensorKind::Temperature));
        let hwmon = folders(&device.join("hwmon")).into_iter().next();
        let chip = |file: &str| read_number(&hwmon.as_ref()?.join(file));
        let power = of_kind(SensorKind::Power).map(|sensor| sensor.value);
        let power = power.or_else(|| {
            // The whole card, or else only its main chip.
            let files = ["energy1_input", "energy2_input"];
            let (energy, file) = files.iter().find_map(|file| Some((chip(file)?, *file)))?;
            let old = self.energy.insert(gpu.id, (now, energy, file));
            let (time, before, _) = old.filter(|(.., old)| *old == file)?;
            let seconds = now.checked_sub(time)?.as_secs_f64();
            let used = energy.checked_sub(before).filter(|used| *used >= 0)?;
            (seconds > 0.0).then(|| used as f64 / 1e6 / seconds)
        });
        // Drivers say 0 while the chip rests; that is no clock.
        let mhz = match gpu.maker {
            GpuMaker::Intel => read_number(&card.join("gt_act_freq_mhz"))
                .or_else(|| number("tile0/gt0/freq0/act_freq"))
                .map(|mhz| mhz as f32),
            _ => chip("freq1_input").map(|hertz| hertz as f32 / 1e6),
        };
        let load = number("gpu_busy_percent").filter(|load| (0..=100).contains(load));
        Gpu {
            load: load.map(|load| load as f32),
            memory_used: bytes("mem_info_vram_used"),
            memory_total: bytes("mem_info_vram_total").filter(|total| *total > 0),
            temperature: temperature.map(|sensor| sensor.value as f32),
            high: temperature
                .and_then(|sensor| sensor.high)
                .map(|limit| limit as f32),
            critical: temperature
                .and_then(|sensor| sensor.critical)
                .map(|limit| limit as f32),
            fan_rpm: of_kind(SensorKind::Fan).map(|sensor| sensor.value as f32),
            power: power.map(|power| power as f32),
            mhz: mhz.filter(|mhz| *mhz > 0.0),
            ..gpu
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::*;
    use crate::reader::Reader;

    /// A computer with one card.
    struct Fake(TempDir);

    impl Fake {
        fn new(vendor: &str) -> Self {
            let fake = Self(tempfile::tempdir().unwrap());
            fake.write("vendor", vendor);
            fake.write("device", "0x73bf\n");
            fake.write("class", "0x030000\n");
            fake.write("drm/card1/dev", "226:1\n");
            fake.write("drm/card1-HDMI-A-1/status", "connected\n");
            let drm = fake.0.path().join("sys/class/drm");
            fs::create_dir_all(&drm).unwrap();
            for name in ["card1", "card1-HDMI-A-1"] {
                symlink(fake.device().join("drm").join(name), drm.join(name)).unwrap();
            }
            symlink(fake.device(), fake.device().join("drm/card1/device")).unwrap();
            fake
        }

        fn device(&self) -> std::path::PathBuf {
            let root = self.0.path().canonicalize().unwrap();
            root.join("sys/devices/pci0000:00/0000:03:00.0")
        }

        /// Writes a file of the card.
        fn write(&self, file: &str, text: &str) {
            let path = self.device().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        /// Gives the card a chip with sensors.
        fn chip(&self, files: &[(&str, &str)]) {
            for (file, text) in files {
                self.write(&format!("hwmon/hwmon4/{file}"), text);
            }
            let all = self.0.path().join("sys/class/hwmon");
            fs::create_dir_all(&all).unwrap();
            let chip = self.device().join("hwmon/hwmon4");
            symlink(&chip, all.join("hwmon4")).unwrap();
            symlink(self.device(), chip.join("device")).unwrap();
        }

        fn reader(&self) -> Reader {
            fs::write(
                self.0.path().join("pci.ids"),
                "1002  AMD\n\t73bf  Navi 21 [Radeon RX 6800]\n",
            )
            .unwrap();
            Reader::new(Roots {
                proc: self.0.path().join("proc"),
                sys: self.0.path().join("sys"),
                run: self.0.path().join("run"),
                pci_ids: self.0.path().join("pci.ids"),
            })
        }
    }

    const AMD_CHIP: [(&str, &str); 9] = [
        ("name", "amdgpu\n"),
        ("temp1_input", "52000\n"),
        ("temp1_label", "edge\n"),
        ("temp1_crit", "100000\n"),
        ("temp2_input", "61000\n"),
        ("temp2_label", "junction\n"),
        ("fan1_input", "1210\n"),
        ("power1_average", "38000000\n"),
        ("freq1_input", "2100000000\n"),
    ];

    #[test]
    fn amd_card_with_all_values() {
        let fake = Fake::new("0x1002\n");
        fake.chip(&AMD_CHIP);
        fake.write("gpu_busy_percent", "37\n");
        fake.write("mem_info_vram_used", "1073741824\n");
        fake.write("mem_info_vram_total", "17163091968\n");
        let snapshot = fake.reader().sample(Duration::ZERO);
        let expected = Gpu {
            id: GpuId::parse("0000:03:00.0").unwrap(),
            maker: GpuMaker::Amd,
            name: Some("Radeon RX 6800".into()),
            load: Some(37.0),
            memory_used: Some(1 << 30),
            memory_total: Some(17_163_091_968),
            temperature: Some(52.0),
            critical: Some(100.0),
            fan_rpm: Some(1210.0),
            power: Some(38.0),
            mhz: Some(2100.0),
            ..Gpu::default()
        };
        assert_eq!(snapshot.gpus, [expected]);
    }

    #[test]
    fn intel_tells_no_load_and_power_only_as_energy() {
        let fake = Fake::new("0x8086\n");
        fake.chip(&[("name", "i915\n"), ("energy1_input", "5000000\n")]);
        fake.write("drm/card1/gt_act_freq_mhz", "0\n");
        let mut reader = fake.reader();
        let first = &reader.sample(Duration::from_secs(1)).gpus[0];
        assert_eq!((first.load, first.power, first.mhz), (None, None, None));
        assert_eq!(first.name, None);
        fake.write("hwmon/hwmon4/energy1_input", "35000000\n");
        fake.write("drm/card1/gt_act_freq_mhz", "1150\n");
        let second = &reader.sample(Duration::from_secs(3)).gpus[0];
        assert_eq!((second.power, second.mhz), (Some(15.0), Some(1150.0)));
        // Another counter must not be compared with the first one.
        fs::remove_file(fake.device().join("hwmon/hwmon4/energy1_input")).unwrap();
        fake.write("hwmon/hwmon4/energy2_input", "95000000\n");
        let third = reader.sample(Duration::from_secs(4)).gpus[0].power;
        fake.write("hwmon/hwmon4/energy2_input", "105000000\n");
        let fourth = reader.sample(Duration::from_secs(5)).gpus[0].power;
        assert_eq!((third, fourth), (None, Some(10.0)));
        // An hour of standby.
        fake.write("hwmon/hwmon4/energy2_input", "115000000\n");
        let fifth = reader.sample(Duration::from_secs(3605)).gpus[0].power;
        assert_eq!(fifth, None);
    }

    #[test]
    fn the_load_of_intel_comes_from_the_programs() {
        let fake = Fake::new("0x8086\n");
        let process = fake.0.path().join("proc/7");
        for folder in ["fd", "fdinfo"] {
            fs::create_dir_all(process.join(folder)).unwrap();
        }
        symlink("/dev/dri/renderD128", process.join("fd/3")).unwrap();
        let mut reader = fake.reader();
        reader.watch_graphics();
        let mut load = |second: u64, used: u64| {
            let text = format!(
                "drm-client-id:\t1\ndrm-pdev:\t0000:03:00.0\ndrm-engine-render:\t{used} ns\n"
            );
            fs::write(process.join("fdinfo/3"), text).unwrap();
            reader.sample(Duration::from_secs(second)).gpus[0].load
        };
        assert_eq!(load(1, 0), None);
        assert_eq!(load(2, 250_000_000), Some(25.0));
        assert_eq!(load(3602, 260_000_000), None, "after standby");
        assert_eq!(load(3603, 260_000_000), Some(0.0));
    }

    #[test]
    fn cards_of_others_are_left_out() {
        let fake = Fake::new("0x10de\n");
        assert!(fake.reader().sample(Duration::ZERO).gpus.is_empty());
    }

    #[test]
    fn a_laptop_card_is_read_rarely_and_never_while_it_sleeps() {
        let fake = Fake::new("0x1002\n");
        fake.chip(&AMD_CHIP);
        fake.write("power/control", "auto\n");
        fake.write("power/runtime_status", "active\n");
        let mut reader = fake.reader();
        let mut values = |second: u64, load: &str| {
            fake.write("gpu_busy_percent", load);
            fake.write("hwmon/hwmon4/temp1_input", &format!("{load}000"));
            let snapshot = reader.sample(Duration::from_secs(second));
            let sensor = snapshot.sensors.iter().find(|s| s.label == "edge");
            (
                snapshot.gpus[0].load,
                sensor.map(|sensor| sensor.value as f32),
                snapshot.gpus[0].asleep,
            )
        };
        assert_eq!(values(0, "10"), (Some(10.0), Some(10.0), false));
        // Card and sensors wait together, although both are read separately.
        assert_eq!(values(9, "20"), (Some(10.0), Some(10.0), false));
        assert_eq!(values(10, "30"), (Some(30.0), Some(30.0), false));
        fake.write("power/runtime_status", "suspended\n");
        assert_eq!(values(20, "40"), (None, None, true));
        fake.write("power/runtime_status", "active\n");
        assert_eq!(values(21, "50"), (Some(50.0), Some(50.0), false));
    }
}
