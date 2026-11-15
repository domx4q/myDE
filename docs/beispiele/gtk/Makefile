# GTK-Projekt für myDE.
#
# Shift+F10 in einer Datei dieses Ordners ruft `make` hier auf und startet danach das Programm.
# myDE nimmt das Programm, das wie die geöffnete Datei heißt (main.c → main), sonst das neueste.
# Fehlerzeilen von gcc sind im Run-Fenster anklickbar (Enter springt hin).
#
# Pakete (Debian): apt install make gcc pkg-config libgtk-4-dev
# GTK 3 statt 4: PKGS := gtk+-3.0 (Paket libgtk-3-dev).

PROG   := main
PKGS   := gtk4
CC     := gcc
CFLAGS := -Wall -Wextra -g -O0 $(shell pkg-config --cflags $(PKGS))
LDLIBS := $(shell pkg-config --libs $(PKGS))
SRCS   := $(wildcard *.c)
OBJS   := $(SRCS:%.c=build/%.o)

all: $(PROG) compile_flags.txt

$(PROG): $(OBJS)
	$(CC) $(CFLAGS) -o $@ $^ $(LDLIBS)

# -MMD: baut neu, wenn sich ein eigener Header ändert.
build/%.o: %.c | build
	$(CC) $(CFLAGS) -MMD -MP -c -o $@ $<

build:
	mkdir -p $@

# Die GTK-Include-Ordner für clangd und für myDEs Fehleranzeige ohne clangd.
compile_flags.txt: Makefile
	{ echo -Wall; echo -Wextra; pkg-config --cflags $(PKGS) | tr ' ' '\n'; } | sed '/^$$/d' > $@

clean:
	rm -rf build $(PROG) compile_flags.txt

-include $(OBJS:.o=.d)
.PHONY: all clean
