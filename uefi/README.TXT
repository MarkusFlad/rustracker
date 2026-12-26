RUSTRACKER for UEFI
===================

A MOD player with pattern display, oscilloscope, spectrum, Mandelbrot, cube,
voxel, lake and demo scene views, written in Rust (without a standard library).
The program of RUSTRACKER for DOS, started by the firmware of today's PCs
instead of DOS: 64-bit, drawing at the screen's resolution (Full HD if the
firmware offers it), with the firmware's graphics output, keyboard and files,
and its own small driver for Intel HD Audio.

Installation: copy the folder EFI onto a USB stick formatted with FAT32 (or
FAT16). It holds EFI\BOOT\BOOTX64.EFI, the path a PC boots from a removable
drive, and the song NEON.MOD. A stick with DOS on it can take it as well: the
PC then starts DOS in legacy (CSM) mode and the Rustracker in UEFI mode.

Start: in the PC's boot menu (often F8, F11 or F12 right after switching on)
choose the entry "UEFI: <name of the stick>". Secure Boot must be switched off
in the firmware setup (the program is not signed). Esc ends the program; after
its messages a key returns to the firmware.

Songs: without a name the program plays NEON.MOD next to BOOTX64.EFI (or in
the root of the stick). Other songs: put them next to it and name one in the
file RTRACK.CFG in the same folder, together with options, e.g.
          /G SONGS\MYSONG.MOD
From the UEFI shell the command line works as well:
          fs0:\EFI\BOOT\BOOTX64.EFI /B MYSONG.MOD

Options:  /B   benchmark: every view for 15 s, then a table of frames per
               second on the screen and in BENCH.TXT, with where the time goes
          /G   keep the firmware's screen mode (often the screen's own
               resolution); a mode larger than 1920 x 1200 is drawn at a
               half (or a third ...) and enlarged. Otherwise the program
               takes 1920 x 1080, or the largest mode up to 1920 x 1200
          /L   320 x 200 as in the DOS edition, in the smallest mode of at
               least 640 x 400 (usually 640 x 480), enlarged
          /N   no sound: the processor's time stamp counter runs the clock
          /U   leave the framebuffer uncached: the program normally makes it
               write-combining (through the page tables, or else an MTRR) and
               puts everything back at the end; /U skips that in case a PC
               does not like it
          /?   help

Keys:     Esc        quit
          Space      pause
          S          stop (back to the start)
          Left/Right previous/next position
          Up/Down    volume (also + and -), on the codec's amplifier
          V          next view
          3          spectrum 2D/3D
          P          colour palette (Mandelbrot, voxel)
          R          voxels coarse/fine
          F          view only (without bar and table)
          B          benchmark (B again cancels, any key closes the table)

Mouse:    If the firmware offers a mouse (or a touchscreen), it works the
          buttons at the top and the position list like in the browser;
          the wheel sets the volume. RTRACK.LOG says which pointer devices
          the firmware has (a USB mouse usually works, a laptop's touchpad
          often not).

Each run writes its messages to RTRACK.LOG next to the program, a benchmark
also its table to BENCH.TXT.

Requirements
  * A PC with x86-64 UEFI firmware (most PCs since about 2012) and a screen
    the firmware can show pictures on. For Full HD a fast processor helps;
    the messages tell whether the framebuffer could be made write-combining
    (otherwise every frame is written uncached, which is slow at Full HD).
  * For sound: Intel HD Audio with an analog output (line out, headphones or
    speakers), 44.1 or 48 kHz. Without it the program plays silently.
  * Secure Boot off.

Tested on a Core i7-4770 (Haswell, 2013) with a Gigabyte board, started from
the "UEFI:" entry of its boot menu: it plays over HD Audio (Realtek ALC898),
in 1920 x 1080. There the firmware covers the framebuffer with an MTRR of its
own, which kept it uncached in the first Full HD run; with write-combining
through the page tables a full frame takes 4.9 instead of 45.8 ms, and most
views reach the full 70 frames per second. On an MSI Vector 17 HX AI laptop
(Core Ultra 9 275HX, 2025) the benchmark scores 247.1 in Full HD, but the
first runs had no sound: its Intel controller reports PCI class 0401 (DSP on),
and its firmware lets devices reach only memory mapped for them (pre-boot
DMA protection). This version handles both and plays there with sound.
The project's CI runs it in QEMU with the OVMF
firmware and an emulated HD Audio controller, and with a test program on Linux
that plays the firmware.

For automatic tests (in RTRACK.CFG or on the command line): /T10 quits after
10 seconds of playback, /B3 runs the benchmark with 3 seconds per view and
then quits, /O switches the PC off at the end.

Source code: https://github.com/MarkusFlad/rustracker
