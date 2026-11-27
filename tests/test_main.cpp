/* Headless test-suite for the Rack host build + module functionality.
 *
 * Links libRack.so (like the standalone adapter) and runs with no GL/window.
 * Five groups:
 *   A. Build/version invariants  — the tagless-build regression at the symptom level
 *      (APP_VERSION must be non-empty and start with the ABI major, exactly the
 *       condition Core's load gate checks in Plugin::fromJson).
 *   B. Core load integration     — the same regression at the outcome level: run a
 *      minimal headless plugin::init() in a temp sandbox and assert Core actually
 *      loads with a valid version. This is the automated form of the manual
 *      "grep the log for Loaded plugin Core" check.
 *   C. CV->MIDI generation       — functional correctness of the conversion the
 *      CVMIDIBus module relies on (dsp::MidiGenerator): note on/off, velocity,
 *      retrigger, and the CV->note/velocity mapping.
 *   D. CVMIDIBus end-to-end       — dlopen the real plugin.so, route its output to the
 *      internal Loopback bus, drive CV, and capture the emitted MIDI on the bus.
 *   E. CVMIDIBus MPE end-to-end   — same, but in MPE mode: assert each polyphonic
 *      voice lands on its own MIDI (member) channel on the bus.
 *
 * Build & run:  make -C tests run      (or: make test  from the repo root)
 * Exit code is non-zero if any check fails.
 */
// Include individual headers (not <rack.hpp>) so the internal-only PRIVATE init
// functions stay callable — this harness is an internal consumer of libRack,
// exactly like adapters/standalone.cpp.
#include <common.hpp>
#include <string.hpp>
#include <math.hpp>
#include <system.hpp>
#include <asset.hpp>
#include <logger.hpp>
#include <random.hpp>
#include <settings.hpp>
#include <midi.hpp>
#include <plugin.hpp>
#include <plugin/Plugin.hpp>
#include <plugin/Model.hpp>
#include <dsp/midi.hpp>
#include <engine/Module.hpp>
#include <context.hpp>
#include <midiloopback.hpp>

#include <dlfcn.h>
#include <cstdio>
#include <cmath>
#include <string>
#include <vector>
#include <unistd.h>

using namespace rack;


// ---- tiny assert framework -------------------------------------------------
static int g_checks = 0;
static int g_failures = 0;
static const char* g_group = "";

#define CHECK(cond) do { \
	g_checks++; \
	if (!(cond)) { g_failures++; \
		std::printf("  FAIL [%s] %s:%d  %s\n", g_group, __FILE__, __LINE__, #cond); } \
} while (0)

#define CHECK_EQ_INT(actual, expected) do { \
	g_checks++; \
	long _a = (long)(actual), _e = (long)(expected); \
	if (_a != _e) { g_failures++; \
		std::printf("  FAIL [%s] %s:%d  %s == %ld, expected %ld\n", \
			g_group, __FILE__, __LINE__, #actual, _a, _e); } \
} while (0)

static void group(const char* name) { g_group = name; std::printf("[%s]\n", name); }


// ---- Group A: build/version invariants -------------------------------------
static void testVersionInvariants() {
	group("A. version invariants");

	// The exact regression: an untagged source build produced an empty APP_VERSION,
	// which made Core's version gate (Plugin::fromJson) reject Core.
	CHECK(!APP_VERSION.empty());
	std::printf("  APP_VERSION = \"%s\"  APP_VERSION_MAJOR = \"%s\"\n",
		APP_VERSION.c_str(), APP_VERSION_MAJOR.c_str());

	// Core's gate: version must start with "<major>." — mirror it here.
	CHECK(string::startsWith(APP_VERSION, APP_VERSION_MAJOR + "."));
}


// ---- Group B: Core load integration ----------------------------------------
static void testCoreLoads(const std::string& systemDir) {
	group("B. Core load integration");

	// Sandbox the user dir so plugin::init() can't touch the real Rack2 install.
	std::string userDir = system::join("/tmp", string::f("rack-test-%d", (int) getpid()));
	system::createDirectory(userDir);

	// Point asset dirs before asset::init() (standalone does the same for -s/-u).
	asset::systemDir = systemDir;
	asset::userDir = userDir;

	// devMode keeps logging on stderr (no log file) and skips the bundled-Fundamental
	// copy path; headless skips all UI/window init.
	settings::devMode = true;
	settings::headless = true;

	// Minimal headless init — the cheap, hardware-free subset of standalone's main().
	system::init();
	system::resetFpuFlags();
	asset::init();
	logger::init();
	random::init();
	string::init();
	settings::init();
	midi::init();

	bool threw = false;
	try {
		plugin::init();
	}
	catch (Exception& e) {
		threw = true;
		std::printf("  plugin::init() threw: %s\n", e.what());
	}
	CHECK(!threw);

	plugin::Plugin* core = plugin::getPlugin("Core");
	CHECK(core != NULL);
	if (core) {
		std::printf("  Loaded Core, version = \"%s\"\n", core->version.c_str());
		// This is precisely what failed before the build-flag fix.
		CHECK(!core->version.empty());
		CHECK(string::startsWith(core->version, APP_VERSION_MAJOR + "."));
		// Core must expose its MIDI<->CV models, including the one CVMIDIBus mirrors.
		CHECK(core->getModel("CV-MIDI") != NULL);
	}

	plugin::destroy();
	system::removeRecursively(userDir);
}


// ---- Group C: CV->MIDI generation correctness ------------------------------

// Capturing sink: same structure as the module's MidiOutput, but records messages
// instead of sending them to a device.
struct CaptureMidi : dsp::MidiGenerator<16> {
	std::vector<midi::Message> msgs;
	void onMessage(const midi::Message& m) override { msgs.push_back(m); }
};

// These mirror CVMIDIBus::process() (copied from Core CV_MIDI) exactly.
static int cvToNote(float v) {
	int note = (int) std::round(v * 12.f + 60.f);
	return math::clamp(note, 0, 127);
}
static int cvToVelocity(float v) {
	int vel = (int) std::round(v / 10.f * 127);
	return math::clamp(vel, 0, 127);
}

static void testCvToMidi() {
	group("C. CV->MIDI generation");

	// Mapping: 0V -> middle C (60), 1V/oct, clamped.
	CHECK_EQ_INT(cvToNote(0.f), 60);
	CHECK_EQ_INT(cvToNote(1.f), 72);
	CHECK_EQ_INT(cvToNote(-1.f), 48);
	CHECK_EQ_INT(cvToNote(100.f), 127);   // clamp high
	CHECK_EQ_INT(cvToNote(-100.f), 0);    // clamp low
	CHECK_EQ_INT(cvToVelocity(10.f), 127);
	CHECK_EQ_INT(cvToVelocity(0.f), 0);

	CaptureMidi g;
	g.reset();
	g.setChannels(1);
	g.setFrame(0);
	g.msgs.clear();

	// Gate rises at 0V pitch with velocity 100 -> one Note On (0x9), note 60, vel 100.
	g.setVelocity(100, 0);
	g.setNoteGate(60, true, 0);
	CHECK_EQ_INT(g.msgs.size(), 1);
	if (g.msgs.size() == 1) {
		CHECK_EQ_INT(g.msgs[0].bytes[0] & 0xF0, 0x90);
		CHECK_EQ_INT(g.msgs[0].bytes[1], 60);
		CHECK_EQ_INT(g.msgs[0].bytes[2], 100);
	}

	// Gate falls -> one Note Off (0x8), note 60.
	g.msgs.clear();
	g.setNoteGate(60, false, 0);
	CHECK_EQ_INT(g.msgs.size(), 1);
	if (g.msgs.size() == 1) {
		CHECK_EQ_INT(g.msgs[0].bytes[0] & 0xF0, 0x80);
		CHECK_EQ_INT(g.msgs[0].bytes[1], 60);
	}

	// Note change while held -> Note Off (old) then Note On (new).
	g.setVelocity(100, 0);
	g.setNoteGate(60, true, 0);   // note on 60
	g.msgs.clear();
	g.setVelocity(90, 0);
	g.setNoteGate(64, true, 0);   // retrigger to 64
	CHECK_EQ_INT(g.msgs.size(), 2);
	if (g.msgs.size() == 2) {
		CHECK_EQ_INT(g.msgs[0].bytes[0] & 0xF0, 0x80);  // off old
		CHECK_EQ_INT(g.msgs[0].bytes[1], 60);
		CHECK_EQ_INT(g.msgs[1].bytes[0] & 0xF0, 0x90);  // on new
		CHECK_EQ_INT(g.msgs[1].bytes[1], 64);
		CHECK_EQ_INT(g.msgs[1].bytes[2], 90);
	}

	// No spurious messages when gate stays low.
	g.msgs.clear();
	g.setNoteGate(64, false, 0);  // release
	g.msgs.clear();
	g.setNoteGate(64, false, 0);  // still low
	CHECK_EQ_INT(g.msgs.size(), 0);
}


// ---- Group D: end-to-end CVMIDIBus -> Loopback bus -------------------------

// A loopback input that records everything it receives from the bus.
struct CaptureInput : midi::Input {
	std::vector<midi::Message> msgs;
	void onMessage(const midi::Message& m) override { msgs.push_back(m); }
};

// Find the generated Note On for `note` among captured messages (channel ignored).
static bool hasNoteOn(const std::vector<midi::Message>& v, int note, int vel) {
	for (const midi::Message& m : v)
		if ((m.bytes[0] & 0xF0) == 0x90 && m.bytes[1] == note && m.bytes[2] == vel)
			return true;
	return false;
}
static bool hasNoteOff(const std::vector<midi::Message>& v, int note) {
	for (const midi::Message& m : v)
		if ((m.bytes[0] & 0xF0) == 0x80 && m.bytes[1] == note)
			return true;
	return false;
}
// Find a Note On for `note` on a specific MIDI channel (used for MPE routing).
static bool hasNoteOnCh(const std::vector<midi::Message>& v, int note, int channel) {
	for (const midi::Message& m : v)
		if ((m.bytes[0] & 0xF0) == 0x90 && (m.bytes[0] & 0x0F) == channel && m.bytes[1] == note)
			return true;
	return false;
}

// dlopen the real built plugin ONCE and cache its CVMIDIBus model. Re-dlopen of an
// already-loaded .so returns the same handle, so its static Model objects are shared;
// calling init() twice would re-addModel and trip `assert(!model->plugin)`. Groups D
// and E each create their own fresh module instance from this one shared Model.
static plugin::Model* loadCVMIDIBusModel(const std::string& systemDir) {
	static plugin::Model* cached = NULL;
	static bool tried = false;
	if (tried) return cached;
	tried = true;

	std::string soPath = systemDir + "/plugins/CVTap/plugin.so";
	void* handle = dlopen(soPath.c_str(), RTLD_NOW | RTLD_LOCAL);
	if (!handle) { std::printf("  dlopen failed: %s\n", dlerror()); return NULL; }

	typedef void (*InitCallback)(plugin::Plugin*);
	InitCallback pluginInit = (InitCallback) dlsym(handle, "init");
	if (!pluginInit) { std::printf("  dlsym(init) failed\n"); return NULL; }

	plugin::Plugin* plug = new plugin::Plugin;
	pluginInit(plug);
	cached = plug->getModel("CVMIDIBus");
	return cached;
}

// Relies on testCoreLoads() having already run the base init (system/asset/etc.).
static void testModuleEndToEnd(const std::string& systemDir) {
	group("D. CVMIDIBus end-to-end (loopback bus)");

	// Stand up just enough context for the internal MIDI bus.
	midiloopback::init();                // registers the "Loopback" driver
	contextSet(new Context);             // so APP works
	APP->midiLoopbackContext = new midiloopback::Context;   // 16 Loopback devices

	// Discover the Loopback driver id by name (don't hardcode the internal -12).
	int loopId = 0;
	bool foundDriver = false;
	for (int id : midi::getDriverIds()) {
		if (midi::getDriver(id)->getName() == "Loopback") { loopId = id; foundDriver = true; break; }
	}
	CHECK(foundDriver);

	plugin::Model* model = loadCVMIDIBusModel(systemDir);
	CHECK(model != NULL);
	if (!model) return;

	engine::Module* m = model->createModule();
	CHECK(m != NULL);
	if (!m) return;

	// Subscribe a capturing input to Loopback device 0.
	CaptureInput cap;
	cap.setDriverId(loopId);
	cap.setDeviceId(0);

	// Route the module's MIDI output to Loopback device 0 WITHOUT touching its
	// (type-hidden) midi port: feed dataFromJson the JSON a loopback-routed
	// midi::Output serializes, so the format is guaranteed symmetric.
	midi::Output route;
	route.setDriverId(loopId);
	route.setDeviceId(0);
	json_t* midiJ = route.toJson();
	json_t* dataJ = json_object();
	json_object_set_new(dataJ, "midi", midiJ);
	m->dataFromJson(dataJ);
	json_decref(dataJ);

	// Drive inputs: PITCH=0V (note 60), GATE high, VEL unpatched (default vel 100).
	// (CVMIDIBus enum order: PITCH_INPUT=0, GATE_INPUT=1, VEL_INPUT=2.)
	m->inputs[0].channels = 1; m->inputs[0].voltages[0] = 0.f;    // PITCH
	m->inputs[1].channels = 1; m->inputs[1].voltages[0] = 10.f;   // GATE high

	engine::Module::ProcessArgs args;
	args.sampleRate = 44100.f;
	args.sampleTime = 1.f / 44100.f;
	args.frame = 0;

	// Gate rises -> Note On 60 vel 100 arrives on the bus.
	cap.msgs.clear();
	m->process(args);
	CHECK(hasNoteOn(cap.msgs, 60, 100));

	// Move pitch up an octave while held -> retrigger: Note Off 60 then Note On 72.
	m->inputs[0].voltages[0] = 1.f;
	cap.msgs.clear();
	m->process(args);
	CHECK(hasNoteOff(cap.msgs, 60));
	CHECK(hasNoteOn(cap.msgs, 72, 100));

	// Gate falls -> Note Off 72.
	m->inputs[1].voltages[0] = 0.f;
	cap.msgs.clear();
	m->process(args);
	CHECK(hasNoteOff(cap.msgs, 72));

	std::printf("  routed CVMIDIBus -> Loopback, captured %s\n",
		foundDriver ? "note on/off on the bus" : "(no driver)");

	delete m;
	// (leave the plugin dlopen'd; process is exiting)
}


// ---- Group E: MPE mode routes each voice to its own MIDI channel -----------
// Reuses the Loopback context/driver stood up by Group D (main() runs D then E).
static void testMpeEndToEnd(const std::string& systemDir) {
	group("E. CVMIDIBus MPE (per-voice channels on the bus)");

	// Rediscover the Loopback driver id (context already initialised by Group D).
	int loopId = 0;
	bool foundDriver = false;
	for (int id : midi::getDriverIds()) {
		if (midi::getDriver(id)->getName() == "Loopback") { loopId = id; foundDriver = true; break; }
	}
	CHECK(foundDriver);

	plugin::Model* model = loadCVMIDIBusModel(systemDir);
	CHECK(model != NULL);
	if (!model) return;

	engine::Module* m = model->createModule();
	CHECK(m != NULL);
	if (!m) return;

	// Capture on Loopback device 1 (keep clear of Group D's device 0).
	CaptureInput cap;
	cap.setDriverId(loopId);
	cap.setDeviceId(1);

	// Route output to device 1 AND enable MPE — both via dataFromJson (the module
	// type is hidden here, and mpeMode is persisted in the module's JSON).
	midi::Output route;
	route.setDriverId(loopId);
	route.setDeviceId(1);
	json_t* dataJ = json_object();
	json_object_set_new(dataJ, "midi", route.toJson());
	json_object_set_new(dataJ, "mpeMode", json_boolean(true));
	m->dataFromJson(dataJ);
	json_decref(dataJ);

	// Two polyphonic voices on PITCH/GATE: voice 0 at 0V (note 60), voice 1 at +1V (72).
	m->inputs[0].channels = 2;                     // PITCH
	m->inputs[0].voltages[0] = 0.f;
	m->inputs[0].voltages[1] = 1.f;
	m->inputs[1].channels = 2;                     // GATE
	m->inputs[1].voltages[0] = 10.f;
	m->inputs[1].voltages[1] = 10.f;

	engine::Module::ProcessArgs args;
	args.sampleRate = 44100.f;
	args.sampleTime = 1.f / 44100.f;
	args.frame = 0;

	cap.msgs.clear();
	m->process(args);

	// MPE lower zone: voice 0 -> member channel 1, voice 1 -> member channel 2.
	CHECK(hasNoteOnCh(cap.msgs, 60, 1));
	CHECK(hasNoteOnCh(cap.msgs, 72, 2));
	// They must NOT be collapsed onto a single channel (the normal-mode behavior).
	CHECK(!hasNoteOnCh(cap.msgs, 72, 1));

	std::printf("  MPE: voice0->ch1 note60, voice1->ch2 note72 captured on the bus\n");

	delete m;
}


int main(int argc, char* argv[]) {
	// argv[1] = Rack system dir (repo root holding Core.json and res/). Default ".".
	std::string systemDir = (argc > 1) ? argv[1] : ".";

	std::printf("Rack test-suite (system dir: %s)\n\n", systemDir.c_str());

	testVersionInvariants();
	testCoreLoads(systemDir);
	testCvToMidi();
	testModuleEndToEnd(systemDir);
	testMpeEndToEnd(systemDir);

	std::printf("\n%d checks, %d failures\n", g_checks, g_failures);
	std::printf(g_failures == 0 ? "PASS\n" : "FAIL\n");
	return g_failures == 0 ? 0 : 1;
}
