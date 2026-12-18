# Makefile - build all C / C++ samples with RCL (self-hosted compiler/linker)
# Usage (from rcl/):   make            or   make all
#                      make clean
# Requires GNU make; rcl.exe must be built first: cargo build --release

RCL      := target/release/rcl.exe
EXDIR    := build/exe
OBJDIR   := build/obj
EXAMPLES := examples

# all sample sources -> names
CSRC  := $(wildcard $(EXAMPLES)/*.c)
CPPSRC:= $(wildcard $(EXAMPLES)/*.cpp)
BASES := $(notdir $(CSRC:.c=) $(CPPSRC:.cpp=))

EXES  := $(addprefix $(EXDIR)/,$(addsuffix .exe,$(BASES)))
OBJS  := $(addprefix $(OBJDIR)/,$(addsuffix .obj,$(BASES)))

.PHONY: all clean rebuild
all: $(EXES) $(OBJS)

# ensure output dirs exist
$(EXDIR) $(OBJDIR):
	mkdir -p $@

# link an exe from a single source (C or C++)
$(EXDIR)/%.exe: $(EXAMPLES)/%.c $(RCL) | $(EXDIR)
	$(RCL) -nologo $< -Fe$@

$(EXDIR)/%.exe: $(EXAMPLES)/%.cpp $(RCL) | $(EXDIR)
	$(RCL) -nologo $< -Fe$@

# compile a COFF object
$(OBJDIR)/%.obj: $(EXAMPLES)/%.c $(RCL) | $(OBJDIR)
	$(RCL) -nologo -c $< -Fo$@

$(OBJDIR)/%.obj: $(EXAMPLES)/%.cpp $(RCL) | $(OBJDIR)
	$(RCL) -nologo -c $< -Fo$@

# build the compiler itself if missing
$(RCL):
	cargo build --release

clean:
	rm -rf $(EXDIR) $(OBJDIR)

rebuild: clean all
