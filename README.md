# OpenCAM

OpenCAM is an open-source desktop CAM project for sheet, tube, and structural work. The native Rust application is being developed independently of the earlier Python prototype.

## OpenCAM 0.0.1

- Import STEP components and inspect them in a shaded viewport.
- Use the grouped toolbar, CAM Operations tree, contextual properties, and toolbar customization in Application Settings.
- Create machine and nozzle presets, attach material presets to individual tools, and save a setup that references the source STEP file.
- Generate sheet review contours from matching planar top and bottom faces. Openings come before the outside profile.
- Generate both end contours on supported round and rectangular tubes and detect through openings in individual flat rectangular walls. Round tube uses X/Z/A and rectangular tube uses X/Y/Z/A in the review post.
- Simulate cut and rapid moves with playback, a scrubber, and work-coordinate readouts.
- Export a Mach 4 plasma program or a Mach review program with separate rapid clearance and positioning moves.

The Rust port supports axis-aligned sheet geometry, round and rectangular tube nesting, and single-component square-end cuts on angle iron and channel. Support for STEP assemblies, wall openings spanning a tube corner, and full-machine collision validation is pending. The default Mach 4 post includes torch commands. Use the Mach review post for torch-free review.

## Build on Windows

Install stable Rust with [rustup](https://rustup.rs/) and
[Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/).
In the Visual Studio installer, select **Desktop development with C++** and
include a Windows SDK. Open a fresh Command Prompt after installation.

Check the prerequisites without compiling:

    "Build OpenCAM.cmd" --check

Then build from the checkout:

    "Build OpenCAM.cmd"

The script pauses on errors so they stay visible when launched from Explorer.

The release executable is `target\release\opencam.exe`. Cargo fetches dependencies on the first build and creates `Cargo.lock` if it is absent. To launch a development build, run `cargo run`.

The Rust sources use a cross-platform desktop stack. Windows is the initial validation target. Native Linux build and graphics validation are pending.

## Windows installer

Install [Inno Setup](https://jrsoftware.org/inno-setup/downloads) 6.4 or later and run:

    "Build Installer.cmd"

If the compiler is installed in a custom location, set `ISCC_EXE` to its full path first.
The build writes `dist\OpenCAM-0.0.1-Windows-x64-Setup.exe`.
Setup installs OpenCAM for the current Windows user and copies the flat [Test Files](Test%20Files)
collection to `Documents\OpenCAM Test Files`. Existing files in that folder are preserved.
Select **Create a desktop shortcut** on the **Additional Tasks** page if you want a desktop icon.
On the last installer page, **Automatically check for updates on startup** is checked by default.
OpenCAM checks GitHub Releases in the background and offers a link when a newer stable version is available.
You can change this preference in **Application Settings**.

## First review

1. Choose **Sheet** or **Tube & Structural** and import a STEP file.
2. Choose **New Setup**. Select the machine, tool, and material preset in **Setup**, then enter the stock dimensions in **Stock**. Select **STEP source uses inches** for STEP files with inch coordinates.
3. Select **Auto Generate Toolpaths** or use **Profile** to pick contours in the viewport. Use **Simulate** to review the sequence or **Post Process** to save a `.tap` file using the machine's assigned post.

Choose the work origin from the Model Box or Stock Box. Rotary strategies assume A rotates about the material axis. Verify the generated program in an offline simulator.

## License

OpenCAM is licensed under [Apache 2.0](LICENSE). Dependencies retain their own licenses.
