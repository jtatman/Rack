# If RACK_DIR is not defined when calling the Makefile, default to two directories above (the Rack repo root).
RACK_DIR ?= ../..

# Pull architecture/OS detection (sets ARCH_LIN/MAC/WIN, ARCH_OS, ARCH_CPU).
include $(RACK_DIR)/arch.mk

# Add .cpp and .c files to the build
SOURCES += $(wildcard src/*.cpp)

# Add files to the ZIP package when running `make dist`
DISTRIBUTABLES += res
DISTRIBUTABLES += $(wildcard LICENSE*)
DISTRIBUTABLES += $(wildcard presets)

# Include the Rack plugin Makefile framework (handles libRack linking, targets, dist, install).
include $(RACK_DIR)/plugin.mk
