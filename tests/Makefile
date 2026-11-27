# Headless test-suite for the Rack host build.
# Links the already-built libRack.so (like adapters/standalone), no GL/window.
#
#   make -C tests run     # build + run (also: `make test` from the repo root)
#   make -C tests clean

RACK_DIR ?= ..

CXX ?= g++
FLAGS := -std=c++11 -g -O2 -Wall -I$(RACK_DIR)/include -I$(RACK_DIR)/dep/include
# Link with -lRack (bare soname) + absolute rpath, like plugin.mk, so the test
# binary resolves libRack.so from any CWD. (deps are whole-archived into it.)
LDFLAGS := -L$(RACK_DIR) -lRack -ldl -static-libstdc++ -static-libgcc -Wl,-rpath=$(abspath $(RACK_DIR))

test: test_main.cpp $(RACK_DIR)/libRack.so
	$(CXX) $(FLAGS) -o test test_main.cpp $(LDFLAGS)

run: test
	./test $(abspath $(RACK_DIR))

clean:
	rm -f test

.PHONY: run clean
