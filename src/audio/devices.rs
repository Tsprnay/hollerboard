//! Device discovery and recognition of virtual audio cables.

use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Default)]
pub struct DeviceList {
    pub inputs: Vec<DeviceInfo>,
    pub outputs: Vec<DeviceInfo>,
}

impl DeviceList {
    pub fn scan(host: &cpal::Host) -> Self {
        let mut list = Self::default();
        for device in host.devices().into_iter().flatten() {
            let Some(info) = describe(&device) else { continue };
            if device.supports_input() {
                list.inputs.push(info.clone());
            }
            if device.supports_output() {
                list.outputs.push(info);
            }
        }
        list.inputs.sort_by_key(|info| info.name.to_lowercase());
        list.outputs.sort_by_key(|info| info.name.to_lowercase());
        list
    }

    /// The output that feeds a virtual microphone, if a cable is installed.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn find_virtual_output(&self) -> Option<&DeviceInfo> {
        let is_cable = |info: &&DeviceInfo| cable_family(&info.name).is_some();
        // VB-CABLE also exposes a 16-channel twin. The plain one is the safer choice.
        self.outputs
            .iter()
            .filter(is_cable)
            .find(|info| !info.name.contains("16ch"))
            .or_else(|| self.outputs.iter().find(is_cable))
    }
}

pub fn describe(device: &cpal::Device) -> Option<DeviceInfo> {
    Some(DeviceInfo { id: device.id().ok()?.to_string(), name: device.description().ok()?.name().to_owned() })
}

/// Identifies the driver behind a virtual cable by the device name.
///
/// An input and an output of the same family are two ends of one cable, so
/// routing one into the other would create a feedback loop.
pub fn cable_family(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    ["vb-audio virtual cable", "blackhole", "hollerboard"].into_iter().find(|family| name.contains(family))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str) -> DeviceInfo {
        DeviceInfo { id: name.into(), name: name.into() }
    }

    #[test]
    fn finds_the_stereo_cable() {
        let list = DeviceList {
            inputs: vec![],
            outputs: vec![
                device("Speakers (USB Audio)"),
                device("CABLE In 16ch (VB-Audio Virtual Cable)"),
                device("CABLE Input (VB-Audio Virtual Cable)"),
            ],
        };
        assert_eq!(list.find_virtual_output().unwrap().name, "CABLE Input (VB-Audio Virtual Cable)");
    }

    #[test]
    fn ordinary_devices_are_not_cables() {
        let list = DeviceList { inputs: vec![], outputs: vec![device("Speakers (USB Audio)")] };
        assert!(list.find_virtual_output().is_none());
    }

    #[test]
    fn both_ends_of_a_cable_share_a_family() {
        assert_eq!(
            cable_family("CABLE Input (VB-Audio Virtual Cable)"),
            cable_family("CABLE Output (VB-Audio Virtual Cable)"),
        );
    }
}
