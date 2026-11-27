#include "plugin.hpp"

Plugin* pluginInstance;

// Rack calls this exported symbol once, right after dlopen()ing plugin.so.
// This is the entire side-loading contract: register Models here and they appear
// in the module browser automatically (Browser::resetModelBoxes iterates plugin->models).
void init(Plugin* p) {
	pluginInstance = p;

	// Add Models here. Order determines browser order within the plugin.
	p->addModel(modelCVTap);
	p->addModel(modelCVMIDIBus);
}
