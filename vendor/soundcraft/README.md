# Soundcraft (vendored)

DSP effects, plugin hosts (CLAP, VST3, AU), audio and MIDI file I/O, from
[Soundcraft](https://github.com/storytold/soundcraft) at commit
`7169dc492eab3d068baa05bd2b0fd303409a86ac`, unmodified. Licence: MIT OR Apache-2.0
([NOTICE](NOTICE)); Backline as a whole is GPL-3.0-or-later.

To update, from the Backline root (`REV` is the Soundcraft commit):

```sh
rm -rf vendor/soundcraft/crates
git -C ../soundcraft archive REV crates/{dsp,clap-host,vst3-host,au-host,audio-io,midi} | tar -x -C vendor/soundcraft
```

Then bump the commit above and copy any new `[workspace.dependencies]` the crates need into
[Cargo.toml](Cargo.toml).
