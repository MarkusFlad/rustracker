RUSTRACKER FOR LINUX
====================

A ProTracker MOD player with visualisations (oscilloscope, spectrum,
Mandelbrot zoom, cube, voxel landscape, lake, demo scene) in an X11 window,
with sound through ALSA. The same renderer as the framebuffer edition in the
browser, natively in Rust, without libraries: the program speaks the X11
protocol itself and loads libasound.so.2 when it starts.

Start:    ./rustracker              plays "Neon Techno" (built in)
          ./rustracker SONG.MOD     plays a song of your own

Needs an X server (also XWayland on a Wayland desktop: DISPLAY must be set)
and, for sound, libasound.so.2 (alsa-lib), which reaches PipeWire or
PulseAudio through ALSA's plugin. Without it the program plays silently.

Options:  --size WxH     window size (default 1280x800)
          --fullscreen   start in fullscreen
          --fps N        frames per second (default 60)
          --device NAME  ALSA device (default "default")
          --no-sound     play without sound
          --no-shm       frames with PutImage instead of shared memory
                         (for an X server on another machine)
          --bench [S]    start the benchmark, S seconds per scene (15)
          --seconds S    quit after S seconds

Keys:     Esc, Q     quit
          Space      pause
          S          stop (back to the start)
          Left/Right previous/next position
          Up/Down    volume (also + and -, and the mouse wheel)
          V          next view
          3          spectrum 2D/3D
          P          colour palette (Mandelbrot, voxel)
          R          voxels coarse/fine
          F          view only, in fullscreen
          F11        fullscreen with bar and table
          L          loop the song (otherwise it stops at the end)
          B          benchmark (B again cancels, any key closes the table)

Mouse:    the buttons at the top and the position list, as in the browser.

The program writes its messages to the terminal; the benchmark table too.
Project: https://github.com/MarkusFlad/rustracker
