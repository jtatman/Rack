//! Ports and the `Module` trait — the unit the engine schedules.
//!
//! Mirrors VCV Rack's `engine::Port` and `engine::Module` (`process` per sample).

/// Maximum polyphony channels on a port, matching VCV's `PORT_MAX_CHANNELS`.
pub const PORT_MAX_CHANNELS: usize = 16;

/// A single input or output port: up to 16 channels of voltage.
///
/// `channels == 0` means "disconnected"; `is_connected()` reflects that, just
/// like `engine::Port`.
#[derive(Clone, Debug)]
pub struct Port {
    pub voltages: [f32; PORT_MAX_CHANNELS],
    pub channels: u8,
}

impl Port {
    pub fn new() -> Self {
        Self {
            voltages: [0.0; PORT_MAX_CHANNELS],
            channels: 0,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.channels > 0
    }

    pub fn channels(&self) -> u8 {
        self.channels
    }

    /// Voltage of channel 0 (the common monophonic case).
    pub fn get_voltage(&self) -> f32 {
        self.voltages[0]
    }

    pub fn get_voltage_channel(&self, c: usize) -> f32 {
        self.voltages[c]
    }

    /// Set channel 0 and mark the port connected (1 channel) if it was not.
    pub fn set_voltage(&mut self, v: f32) {
        self.voltages[0] = v;
        if self.channels == 0 {
            self.channels = 1;
        }
    }

    pub fn set_voltage_channel(&mut self, v: f32, c: usize) {
        self.voltages[c] = v;
    }

    pub fn set_channels(&mut self, channels: u8) {
        self.channels = channels;
    }
}

impl Default for Port {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-sample context handed to every module, like VCV's `Module::ProcessArgs`.
#[derive(Clone, Copy, Debug)]
pub struct ProcessArgs {
    pub sample_rate: f32,
    pub sample_time: f32,
    pub frame: i64,
}

/// Metadata describing one runtime parameter — enough for a host CLI or a
/// context menu to present it. `options` lists labels for a discrete/enum param
/// (e.g. scale names); empty for a continuous one.
#[derive(Clone, Copy, Debug)]
pub struct ParamInfo {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub options: &'static [&'static str],
}

impl ParamInfo {
    pub const fn new(name: &'static str, min: f32, max: f32, default: f32) -> Self {
        Self { name, min, max, default, options: &[] }
    }
    pub const fn enumerated(name: &'static str, options: &'static [&'static str], default: f32) -> Self {
        Self { name, min: 0.0, max: 0.0, default, options }
    }
}

/// A processing node. Implementors read their inputs/params and write their
/// outputs in `process`, called once per audio sample.
///
/// `Send` is required because the engine hands modules to worker threads.
pub trait Module: Send {
    /// Advance by one audio sample.
    fn process(&mut self, args: &ProcessArgs);

    /// Read an input port (used by the engine for cable propagation).
    fn input(&self, id: usize) -> &Port;
    /// Mutable input port (cable propagation writes the upstream voltages here).
    fn input_mut(&mut self, id: usize) -> &mut Port;
    /// Read an output port.
    fn output(&self, id: usize) -> &Port;

    /// Number of runtime parameters this module exposes (0 by default).
    fn num_params(&self) -> usize {
        0
    }
    /// Current value of parameter `id`.
    fn param(&self, _id: usize) -> f32 {
        0.0
    }
    /// Set parameter `id` (modules clamp as needed). Safe to call between blocks.
    fn set_param(&mut self, _id: usize, _value: f32) {}
    /// Metadata for parameter `id`.
    fn param_info(&self, _id: usize) -> ParamInfo {
        ParamInfo::new("", 0.0, 1.0, 0.0)
    }
}

/// Convenience bundle of ports, so concrete modules can hold `Ports` and get
/// the trait accessors for free via [`impl_module_ports!`].
#[derive(Clone, Debug, Default)]
pub struct Ports {
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
}

impl Ports {
    pub fn new(num_inputs: usize, num_outputs: usize) -> Self {
        Self {
            inputs: vec![Port::new(); num_inputs],
            outputs: vec![Port::new(); num_outputs],
        }
    }
}
