#pragma once
// The ONLY Rack header a plugin may include. Everything in the public API comes through here.
#include <rack.hpp>

using namespace rack;

// The global Plugin instance, set in init(). Passed to asset::plugin() to resolve res/ paths.
extern Plugin* pluginInstance;

// Declare every Model the plugin registers. One per module.
extern Model* modelCVTap;
extern Model* modelCVMIDIBus;
