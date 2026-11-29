use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PipeWireSink {
    sink_name: String,
    description: String,
    is_default: bool,
}

/// Returns `true` if a Linux ALSA/PipeWire device or description is raw/virtual/HDMI clutter
/// that should be hidden from the user-facing audio output selector.
#[cfg(any(target_os = "linux", test))]
fn is_filtered_linux_device_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    const BLOCKED_SUBSTRINGS: &[&str] = &[
        "hdmi",
        "nvidia",
        "hda nvidia",
        "iec958",
        "spdif",
        "surround",
        "dmix",
        "dsnoop",
        "sysdefault",
        "auto_null",
        "dummy",
        "null",
        "jack",
        "oss",
        "lavrate",
        "samplerate",
        "speex",
        "upmix",
        "vdownmix",
        "front:",
        "rear:",
        "center_lfe",
        "side:",
    ];
    BLOCKED_SUBSTRINGS.iter().any(|tok| lower.contains(tok))
}

#[cfg(any(target_os = "linux", test))]
fn parse_pactl_json_sinks(json_str: &str, default_sink: Option<&str>) -> Vec<PipeWireSink> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(json_str)
    else {
        return Vec::new();
    };

    let mut sinks = Vec::new();
    for item in items {
        let Some(sink_name) = item.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                item.pointer("/properties/node.description")
                    .and_then(serde_json::Value::as_str)
            })
            .or_else(|| {
                item.pointer("/properties/device.description")
                    .and_then(serde_json::Value::as_str)
            })
            .unwrap_or(sink_name)
            .trim();

        if is_filtered_linux_device_name(sink_name) || is_filtered_linux_device_name(description) {
            continue;
        }

        let is_default = default_sink == Some(sink_name);
        sinks.push(PipeWireSink {
            sink_name: sink_name.to_string(),
            description: description.to_string(),
            is_default,
        });
    }
    sinks
}

#[cfg(any(target_os = "linux", test))]
fn parse_pactl_text_sinks(text: &str, default_sink: Option<&str>) -> Vec<PipeWireSink> {
    let mut sinks = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_desc: Option<String> = None;

    let flush = |name: &mut Option<String>, desc: &mut Option<String>, out: &mut Vec<PipeWireSink>| {
        if let Some(sink_name) = name.take() {
            let description = desc.take().unwrap_or_else(|| sink_name.clone());
            if !is_filtered_linux_device_name(&sink_name)
                && !is_filtered_linux_device_name(&description)
            {
                let is_default = default_sink == Some(sink_name.as_str());
                out.push(PipeWireSink {
                    sink_name,
                    description,
                    is_default,
                });
            }
        } else {
            *desc = None;
        }
    };

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Sink #") {
            flush(&mut cur_name, &mut cur_desc, &mut sinks);
        } else if let Some(val) = trimmed.strip_prefix("Name:") {
            cur_name = Some(val.trim().to_string());
        } else if let Some(val) = trimmed.strip_prefix("Description:") {
            cur_desc = Some(val.trim().to_string());
        } else if cur_desc.is_none()
            && let Some(val) = trimmed.strip_prefix("node.description =")
        {
            cur_desc = Some(val.trim().trim_matches('"').to_string());
        }
    }
    flush(&mut cur_name, &mut cur_desc, &mut sinks);
    sinks
}

#[cfg(target_os = "linux")]
fn query_pipewire_sinks() -> Vec<PipeWireSink> {
    use std::process::Command;

    let default_sink = Command::new("pactl")
        .arg("get-default-sink")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    // Prefer structured JSON output (`pactl -f json list sinks`) on modern PipeWire / PulseAudio
    if let Ok(out) = Command::new("pactl")
        .args(["-f", "json", "list", "sinks"])
        .output()
        && out.status.success()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let parsed = parse_pactl_json_sinks(&stdout, default_sink.as_deref());
        if !parsed.is_empty() {
            return parsed;
        }
    }

    // Fallback to plain text `pactl list sinks`
    if let Ok(out) = Command::new("pactl").args(["list", "sinks"]).output()
        && out.status.success()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        return parse_pactl_text_sinks(&stdout, default_sink.as_deref());
    }

    Vec::new()
}

/// Enumerates clean, human-readable audio output devices:
/// - On Linux: queries PipeWire/PulseAudio (`pactl list sinks`) to expose real device names
///   (e.g. analog speakers, USB DACs / headphones) while hiding HDMI, NVIDIA, and raw ALSA clutter.
/// - On Windows/macOS (or fallback): enumerates `cpal` output devices.
pub fn list_output_devices() -> Vec<OutputDeviceInfo> {
    #[cfg(target_os = "linux")]
    {
        let pw_sinks = query_pipewire_sinks();
        if !pw_sinks.is_empty() {
            return pw_sinks
                .into_iter()
                .map(|s| OutputDeviceInfo {
                    name: s.description,
                    is_default: s.is_default,
                })
                .collect();
        }
    }

    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| d.name().ok());

    let mut result = Vec::new();
    if let Ok(devices) = host.output_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                #[cfg(target_os = "linux")]
                if is_filtered_linux_device_name(&name) {
                    continue;
                }
                let is_default = default_name.as_deref() == Some(name.as_str());
                result.push(OutputDeviceInfo { name, is_default });
            }
        }
    }
    result
}

/// Resolves the requested output device. On Linux PipeWire/PulseAudio systems, selecting a
/// human-readable sink description routes playback via `pactl set-default-sink` and opens
/// the PipeWire/PulseAudio `cpal` output stream cleanly without ALSA device-busy conflicts.
pub fn resolve_output_device(preferred_name: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();

    #[cfg(target_os = "linux")]
    if let Some(target) = preferred_name {
        let sinks = query_pipewire_sinks();
        if let Some(matched) = sinks
            .iter()
            .find(|s| s.description == target || s.sink_name == target)
        {
            let _ = std::process::Command::new("pactl")
                .args(["set-default-sink", &matched.sink_name])
                .status();
            // Open PipeWire/PulseAudio ALSA bridge device so audio follows the chosen sink cleanly
            if let Ok(mut devices) = host.output_devices()
                && let Some(bridge) = devices.find(|d| {
                    d.name()
                        .ok()
                        .is_some_and(|n| matches!(n.as_str(), "pipewire" | "pulse" | "default"))
                })
            {
                return Some(bridge);
            }
            return host.default_output_device();
        }
    }

    if let Some(target) = preferred_name
        && let Ok(mut devices) = host.output_devices()
        && let Some(found) = devices.find(|d| d.name().ok().as_deref() == Some(target))
    {
        return Some(found);
    }
    host.default_output_device()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_linux_alsa_hdmi_and_nvidia_clutter() {
        assert!(is_filtered_linux_device_name("hdmi:CARD=NVidia,DEV=0"));
        assert!(is_filtered_linux_device_name("HDA NVidia Digital Stereo (HDMI)"));
        assert!(is_filtered_linux_device_name("iec958:CARD=Generic,DEV=0"));
        assert!(is_filtered_linux_device_name("surround51:CARD=Generic"));
        assert!(is_filtered_linux_device_name("dmix:CARD=Generic"));
        assert!(is_filtered_linux_device_name("sysdefault:CARD=Generic"));
        assert!(is_filtered_linux_device_name("null"));
        assert!(is_filtered_linux_device_name("jack"));
        assert!(is_filtered_linux_device_name("oss"));

        assert!(!is_filtered_linux_device_name("Dahili Ses Analog Stereo"));
        assert!(!is_filtered_linux_device_name("Moondrop Dawn Pro 2"));
        assert!(!is_filtered_linux_device_name("USB Audio DAC"));
    }

    #[test]
    fn parses_pactl_json_sinks_with_human_descriptions_and_filters_hdmi() {
        let sample = r#"[
            {
                "name": "alsa_output.pci-0000_01_00.1.hdmi-stereo",
                "description": "GA104 High Definition Audio Controller (NVIDIA HDMI)",
                "properties": { "node.description": "NVIDIA HDMI" }
            },
            {
                "name": "alsa_output.pci-0000_00_1f.3.analog-stereo",
                "description": "Dahili Ses Analog Stereo",
                "properties": { "node.description": "Dahili Ses Analog Stereo" }
            },
            {
                "name": "alsa_output.usb-MOONDROP_Dawn_Pro_2-00.analog-stereo",
                "description": "Moondrop Dawn Pro 2 Analog Stereo",
                "properties": { "node.description": "Moondrop Dawn Pro 2" }
            }
        ]"#;

        let sinks = parse_pactl_json_sinks(
            sample,
            Some("alsa_output.usb-MOONDROP_Dawn_Pro_2-00.analog-stereo"),
        );
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].description, "Dahili Ses Analog Stereo");
        assert!(!sinks[0].is_default);
        assert_eq!(sinks[1].description, "Moondrop Dawn Pro 2 Analog Stereo");
        assert!(sinks[1].is_default);
    }
}
