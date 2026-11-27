#include "plugin.hpp"


/** CVMIDIBus — capture polyphonic CV and emit it as MIDI onto any output, including
the internal Loopback bus.

This is the first "real" module of the fork: it converts control voltages (pitch,
gate, velocity, aftertouch, pitch-bend, mod, and transport) into MIDI messages and
hands them to a rack::midi::Output. The output's driver/device/channel are chosen at
runtime via the standard MidiDisplay selector — picking the "Loopback" driver routes
the MIDI onto Rack's internal bus so other modules in the patch can consume it, which
is the whole point of "CV-capture to a MIDI bus".

Two capture modes:
  - Normal: all voices on the one MIDI channel chosen in the selector (like Core CV_MIDI).
  - MPE: each polyphonic voice is emitted on its own MIDI channel (member channels
    1..15, master 0), with per-voice pitch-bend/mod/aftertouch read polyphonically from
    the PW/MW/AFT inputs. This is genuinely beyond Core CV_MIDI, whose generator only
    emits on a single channel — MPE here routes each voice's messages straight to the
    output device so the per-voice channel survives the Output's channel override.
*/
struct MidiOutput : midi::Output {
	/** Normal-mode generator: one polyphonic stream on the UI-selected channel. */
	struct PolyGen : dsp::MidiGenerator<PORT_MAX_CHANNELS> {
		MidiOutput* out = NULL;
		void onMessage(const midi::Message& message) override {
			// Output::sendMessage stamps the UI channel onto non-system messages.
			out->Output::sendMessage(message);
		}
	};
	/** MPE-mode generator: one monophonic stream per voice, stamped with that voice's
	MIDI (member) channel and sent straight to the device, bypassing the channel override. */
	struct VoiceGen : dsp::MidiGenerator<1> {
		MidiOutput* out = NULL;
		uint8_t midiChannel = 0;
		void onMessage(const midi::Message& message) override {
			out->sendVoiceMessage(message, midiChannel);
		}
	};

	PolyGen gen;
	VoiceGen voices[PORT_MAX_CHANNELS];
	bool mpeMode = false;

	MidiOutput() {
		gen.out = this;
		for (int c = 0; c < PORT_MAX_CHANNELS; c++) {
			voices[c].out = this;
			// MPE lower zone: master = channel 0, members = channels 1..15.
			voices[c].midiChannel = (uint8_t) ((c < 15) ? (c + 1) : 15);
		}
		reset();
	}

	/** Send a per-voice MIDI message directly to the device, stamping its channel
	(system messages, status 0xf, carry no channel). This deliberately bypasses
	Output::sendMessage so each MPE voice keeps its own channel. */
	void sendVoiceMessage(const midi::Message& message, uint8_t ch) {
		if (!outputDevice)
			return;
		midi::Message msg = message;
		if (msg.getStatus() != 0xf)
			msg.setChannel(ch);
		try {
			outputDevice->sendMessage(msg);
		}
		catch (Exception& e) {
			// Swallow, like Output::sendMessage, to avoid flooding the log.
			(void) e;
		}
	}

	void reset() {
		Output::reset();
		gen.reset();
		for (int c = 0; c < PORT_MAX_CHANNELS; c++)
			voices[c].reset();
	}

	void panic() {
		gen.panic();
		for (int c = 0; c < PORT_MAX_CHANNELS; c++)
			voices[c].panic();
	}

	void setFrame(int64_t frame) {
		gen.setFrame(frame);
		for (int c = 0; c < PORT_MAX_CHANNELS; c++)
			voices[c].setFrame(frame);
	}
};


struct CVMIDIBus : Module {
	enum ParamId {
		PARAMS_LEN
	};
	enum InputId {
		PITCH_INPUT,
		GATE_INPUT,
		VEL_INPUT,
		AFT_INPUT,
		PW_INPUT,
		MW_INPUT,
		CLK_INPUT,
		START_INPUT,
		STOP_INPUT,
		INPUTS_LEN
	};
	enum OutputId {
		OUTPUTS_LEN
	};
	enum LightId {
		MIDI_LIGHT,
		LIGHTS_LEN
	};

	MidiOutput midiOutput;
	// Rate-limit continuous CC traffic so we don't saturate the (virtual) MIDI bus.
	dsp::Timer rateLimiterTimer;

	CVMIDIBus() {
		config(PARAMS_LEN, INPUTS_LEN, OUTPUTS_LEN, LIGHTS_LEN);
		configInput(PITCH_INPUT, "1V/octave pitch");
		configInput(GATE_INPUT, "Gate");
		configInput(VEL_INPUT, "Velocity");
		configInput(AFT_INPUT, "Aftertouch");
		configInput(PW_INPUT, "Pitch wheel");
		configInput(MW_INPUT, "Mod wheel");
		configInput(CLK_INPUT, "Clock");
		configInput(START_INPUT, "Start trigger");
		configInput(STOP_INPUT, "Stop trigger");
		onReset();
	}

	void onReset() override {
		midiOutput.reset();
	}

	void process(const ProcessArgs& args) override {
		// MIDI is ~3125 B/s; CC messages are 3 bytes. Cap continuous CC emission at 200 Hz.
		const float rateLimiterPeriod = 1 / 200.f;
		bool rateLimiterTriggered = (rateLimiterTimer.process(args.sampleTime) >= rateLimiterPeriod);
		if (rateLimiterTriggered)
			rateLimiterTimer.time -= rateLimiterPeriod;

		midiOutput.setFrame(args.frame);

		// Polyphony follows the pitch input's channel count.
		uint8_t channels = inputs[PITCH_INPUT].getChannels();

		if (midiOutput.mpeMode) {
			processMpe(channels, rateLimiterTriggered);
		}
		else {
			processNormal(channels, rateLimiterTriggered);
		}

		// Transport (system messages, channel-agnostic) always flow through the poly
		// generator — correct in both modes.
		midiOutput.gen.setClock(inputs[CLK_INPUT].getVoltage() >= 1.f);
		midiOutput.gen.setStart(inputs[START_INPUT].getVoltage() >= 1.f);
		midiOutput.gen.setStop(inputs[STOP_INPUT].getVoltage() >= 1.f);

		// Activity LED: lit while any channel holds an open gate.
		bool anyGate = false;
		for (int c = 0; c < channels; c++) {
			if (inputs[GATE_INPUT].getPolyVoltage(c) >= 1.f) {
				anyGate = true;
				break;
			}
		}
		lights[MIDI_LIGHT].setBrightnessSmooth(anyGate ? 1.f : 0.f, args.sampleTime);
	}

	/** All voices on the one selected MIDI channel (Core CV_MIDI behavior). */
	void processNormal(uint8_t channels, bool rateLimiterTriggered) {
		// Make sure no MPE voices are left sounding (releases any that were on).
		for (int c = 0; c < PORT_MAX_CHANNELS; c++)
			midiOutput.voices[c].setNoteGate(midiOutput.voices[c].notes[0], false, 0);

		midiOutput.gen.setChannels(channels);
		for (int c = 0; c < channels; c++) {
			int vel = (int) std::round(inputs[VEL_INPUT].getNormalPolyVoltage(10.f * 100 / 127, c) / 10.f * 127);
			vel = clamp(vel, 0, 127);
			midiOutput.gen.setVelocity(vel, c);

			int note = (int) std::round(inputs[PITCH_INPUT].getVoltage(c) * 12.f + 60.f);
			note = clamp(note, 0, 127);
			bool gate = inputs[GATE_INPUT].getPolyVoltage(c) >= 1.f;
			midiOutput.gen.setNoteGate(note, gate, c);

			int aft = (int) std::round(inputs[AFT_INPUT].getPolyVoltage(c) / 10.f * 127);
			aft = clamp(aft, 0, 127);
			midiOutput.gen.setKeyPressure(aft, c);
		}

		if (rateLimiterTriggered) {
			int pw = (int) std::round((inputs[PW_INPUT].getVoltage() + 5.f) / 10.f * 0x4000);
			pw = clamp(pw, 0, 0x3fff);
			midiOutput.gen.setPitchWheel(pw);

			int mw = (int) std::round(inputs[MW_INPUT].getVoltage() / 10.f * 127);
			mw = clamp(mw, 0, 127);
			midiOutput.gen.setModWheel(mw);
		}
	}

	/** Each voice on its own MIDI channel, with per-voice bend/mod/aftertouch. */
	void processMpe(uint8_t channels, bool rateLimiterTriggered) {
		// Keep the normal poly generator silent (transport still uses it below).
		midiOutput.gen.setChannels(0);

		// MPE lower zone provides 15 member channels.
		uint8_t mpeChannels = (channels < 15) ? channels : 15;

		for (int c = 0; c < mpeChannels; c++) {
			int vel = (int) std::round(inputs[VEL_INPUT].getNormalPolyVoltage(10.f * 100 / 127, c) / 10.f * 127);
			vel = clamp(vel, 0, 127);
			midiOutput.voices[c].setVelocity(vel, 0);

			int note = (int) std::round(inputs[PITCH_INPUT].getVoltage(c) * 12.f + 60.f);
			note = clamp(note, 0, 127);
			bool gate = inputs[GATE_INPUT].getPolyVoltage(c) >= 1.f;
			midiOutput.voices[c].setNoteGate(note, gate, 0);

			int aft = (int) std::round(inputs[AFT_INPUT].getPolyVoltage(c) / 10.f * 127);
			aft = clamp(aft, 0, 127);
			midiOutput.voices[c].setKeyPressure(aft, 0);

			if (rateLimiterTriggered) {
				// Per-voice pitch bend and mod, read polyphonically.
				int pw = (int) std::round((inputs[PW_INPUT].getPolyVoltage(c) + 5.f) / 10.f * 0x4000);
				pw = clamp(pw, 0, 0x3fff);
				midiOutput.voices[c].setPitchWheel(pw);

				int mw = (int) std::round(inputs[MW_INPUT].getPolyVoltage(c) / 10.f * 127);
				mw = clamp(mw, 0, 127);
				midiOutput.voices[c].setModWheel(mw);
			}
		}
		// Silence any voices above the active count (sends their note-offs).
		for (int c = mpeChannels; c < PORT_MAX_CHANNELS; c++)
			midiOutput.voices[c].setNoteGate(midiOutput.voices[c].notes[0], false, 0);
	}

	json_t* dataToJson() override {
		json_t* rootJ = json_object();
		json_object_set_new(rootJ, "midi", midiOutput.toJson());
		json_object_set_new(rootJ, "mpeMode", json_boolean(midiOutput.mpeMode));
		return rootJ;
	}

	void dataFromJson(json_t* rootJ) override {
		json_t* midiJ = json_object_get(rootJ, "midi");
		if (midiJ)
			midiOutput.fromJson(midiJ);

		json_t* mpeModeJ = json_object_get(rootJ, "mpeMode");
		if (mpeModeJ)
			midiOutput.mpeMode = json_boolean_value(mpeModeJ);
	}
};


struct CVMIDIBusWidget : ModuleWidget {
	CVMIDIBusWidget(CVMIDIBus* module) {
		setModule(module);
		setPanel(createPanel(asset::plugin(pluginInstance, "res/CVMIDIBus.svg")));

		addChild(createWidget<ScrewSilver>(Vec(RACK_GRID_WIDTH, 0)));
		addChild(createWidget<ScrewSilver>(Vec(box.size.x - 2 * RACK_GRID_WIDTH, 0)));
		addChild(createWidget<ScrewSilver>(Vec(RACK_GRID_WIDTH, RACK_GRID_HEIGHT - RACK_GRID_WIDTH)));
		addChild(createWidget<ScrewSilver>(Vec(box.size.x - 2 * RACK_GRID_WIDTH, RACK_GRID_HEIGHT - RACK_GRID_WIDTH)));

		// MIDI driver/device/channel selector. Choosing "Loopback" routes to the internal bus.
		app::MidiDisplay* display = createWidget<app::MidiDisplay>(mm2px(Vec(0.0, 13.039)));
		display->box.size = mm2px(Vec(40.64, 29.021));
		display->setMidiPort(module ? &module->midiOutput : NULL);
		addChild(display);

		// Activity LED (channel-0 gate), centered above the port grid.
		addChild(createLightCentered<MediumLight<GreenLight>>(mm2px(Vec(20.32, 52.0)), module, CVMIDIBus::MIDI_LIGHT));

		// 3x3 port grid (mirrors Core CV_MIDI placement).
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(7.906, 64.347)), module, CVMIDIBus::PITCH_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(20.249, 64.347)), module, CVMIDIBus::GATE_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(32.591, 64.347)), module, CVMIDIBus::VEL_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(7.906, 80.603)), module, CVMIDIBus::AFT_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(20.249, 80.603)), module, CVMIDIBus::PW_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(32.591, 80.603)), module, CVMIDIBus::MW_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(7.906, 96.859)), module, CVMIDIBus::CLK_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(20.249, 96.859)), module, CVMIDIBus::START_INPUT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(32.591, 96.859)), module, CVMIDIBus::STOP_INPUT));
	}

	void appendContextMenu(Menu* menu) override {
		CVMIDIBus* module = dynamic_cast<CVMIDIBus*>(this->module);

		menu->addChild(new MenuSeparator);

		menu->addChild(createBoolMenuItem("MPE mode", "",
			[=]() {
				return module->midiOutput.mpeMode;
			},
			[=](bool enabled) {
				// Clear any sounding notes before switching capture topology.
				module->midiOutput.panic();
				module->midiOutput.mpeMode = enabled;
			}
		));

		menu->addChild(createMenuItem("Reset MIDI (Panic)", "",
			[=]() {module->midiOutput.panic();}
		));
	}
};


// The slug "CVMIDIBus" MUST match the module slug in plugin.json.
Model* modelCVMIDIBus = createModel<CVMIDIBus, CVMIDIBusWidget>("CVMIDIBus");
