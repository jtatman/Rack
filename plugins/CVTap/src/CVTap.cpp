#include "plugin.hpp"


/** CVTap — a minimal "duplicate a signal and send it outbound" module.

Reads a (polyphonic) CV input and mirrors it to an output, lighting an LED with the
channel-0 level. It is deliberately tiny: its job is to prove the plugin ABI and the
engine's port/process model end to end — config(), process(), polyphony, and the
ModuleWidget/panel/registration stack — on the way to a real CV-capture module.
*/
struct CVTap : Module {
	enum ParamId {
		PARAMS_LEN
	};
	enum InputId {
		CV_INPUT,
		INPUTS_LEN
	};
	enum OutputId {
		CV_OUTPUT,
		OUTPUTS_LEN
	};
	enum LightId {
		LEVEL_LIGHT,
		LIGHTS_LEN
	};

	CVTap() {
		config(PARAMS_LEN, INPUTS_LEN, OUTPUTS_LEN, LIGHTS_LEN);
		configInput(CV_INPUT, "CV");
		configOutput(CV_OUTPUT, "Duplicated CV");
		// When bypassed, route the input straight to the output.
		configBypass(CV_INPUT, CV_OUTPUT);
	}

	void process(const ProcessArgs& args) override {
		// Match output polyphony to the input (at least 1 channel).
		int channels = std::max(1, inputs[CV_INPUT].getChannels());
		outputs[CV_OUTPUT].setChannels(channels);

		// Straight passthrough / duplication, per channel.
		for (int c = 0; c < channels; c++) {
			float v = inputs[CV_INPUT].getPolyVoltage(c);
			outputs[CV_OUTPUT].setVoltage(v, c);
		}

		// Level LED from channel-0 magnitude (±10V -> 0..1), smoothed so it doesn't flicker.
		float level = std::fabs(inputs[CV_INPUT].getVoltage()) / 10.f;
		lights[LEVEL_LIGHT].setBrightnessSmooth(level, args.sampleTime);
	}
};


struct CVTapWidget : ModuleWidget {
	CVTapWidget(CVTap* module) {
		setModule(module);
		setPanel(createPanel(asset::plugin(pluginInstance, "res/CVTap.svg")));

		// Mounting screws (top-left, bottom-right) — cosmetic, standard for VCV panels.
		addChild(createWidget<ScrewSilver>(Vec(RACK_GRID_WIDTH, 0)));
		addChild(createWidget<ScrewSilver>(Vec(box.size.x - 2 * RACK_GRID_WIDTH, RACK_GRID_HEIGHT - RACK_GRID_WIDTH)));

		// Components are positioned in millimeters and converted to the 380px-tall panel via mm2px().
		addChild(createLightCentered<MediumLight<GreenLight>>(mm2px(Vec(10.16, 28.0)), module, CVTap::LEVEL_LIGHT));
		addInput(createInputCentered<PJ301MPort>(mm2px(Vec(10.16, 96.0)), module, CVTap::CV_INPUT));
		addOutput(createOutputCentered<PJ301MPort>(mm2px(Vec(10.16, 112.0)), module, CVTap::CV_OUTPUT));
	}
};


// The factory. "CVTap" MUST match the module slug in plugin.json.
Model* modelCVTap = createModel<CVTap, CVTapWidget>("CVTap");
