<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Battery: Check battery health, charging and overnight drain"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Battery</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Battery/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Battery/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Battery/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Battery/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#get-a-report">Get a report</a> &middot; <a href="#shortcuts">Shortcuts</a> &middot; <a href="#privacy">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Battery/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Battery is an offline Windows battery report reader. Compare full-charge estimates with design capacity, explore charge changes between readings and see how much energy was lost during observed portions of the night.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Battery/releases/latest/download/Battery-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Battery/releases/latest/download/Battery-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Battery/releases/latest/download/Battery-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Battery/releases/latest/download/Battery-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Battery** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Battery.exe`. Keep `rusty-battery-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Battery.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Battery-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Battery/releases/latest/download/SHA256SUMS.txt) from the same release.

## Get a report

Choose **Generate** to ask Windows for a new XML battery report. No continuous monitoring is needed. To use an existing report, choose **Open** or drop one file onto the window. Windows' default HTML battery report is not XML; to create a separate XML copy in a writable directory, use `powercfg /batteryreport /output battery.xml /xml`.

**Export JSON** saves the measurements for later use, including historical periods and readings. Opening or generating replaces the current view on success. Export before switching reports if you want to keep the current measurements.

## Understand health and capacity

**Health** shows each installed pack and the ratio of combined full charge to combined design capacity when compatible. This is not the current charge. Gauge calibration can produce rises or values over 100%. **Capacity** filters by the last recorded history date. Select a chart column or period for dates, cycle count and capacities. Historical change uses the first and last known full capacities in the latest comparable span; reported replacements and changes in design capacity restart that span.

When Windows provides recognizable active or connected-standby durations, switch the chart to compare hours on AC and battery per period. The AC share is measured time connected to power, not charging time. Periods can vary in length; missing or ambiguous durations are not treated as zero.

## Inspect sessions and overnight drain

**Sessions** joins adjacent intervals with the same AC or battery source, even across activity changes. Switch to individual intervals to compare consecutive readings up to 24 hours apart. Search dates and states, filter AC gains or battery use, or sort by duration and energy change. Select a row to inspect endpoints and constituent intervals. AC means connected, not necessarily charging. A gain means the measured charge increased while on AC; it is not charger output.

**Overnight** uses complete, non-overlapping on-battery intervals inside the selected local hours. Drag or edit the hours. Select a night to see the actual coverage and states. The rate divides net loss by observed hours, not by the entire night. Negative loss indicates a gain. Missing periods are not interpolated and active use is not separated from sleep. UTC endpoints are preferred for elapsed time. Explicit EnergyDrains records are a fallback when recent usage lacks measurable on-battery intervals.

## Shortcuts

F5 or Ctrl+R generates; Ctrl+O opens; Ctrl+E exports; Ctrl+1–5 changes views; Ctrl+F searches Sessions; Tab and Enter navigate controls and rows; Esc closes details; Ctrl+B toggles the sidebar.

## Privacy

Battery reports require no network, telemetry, elevation or power-setting changes. Generated XML may contain machine and battery identifiers. It is created in a private working folder under `%LOCALAPPDATA%\Rusty\Battery.WinUI` and removed after parsing; an interrupted process may leave a `scan-` folder there. Appearance preferences are local. The JSON export excludes computer names and battery serial numbers but includes manufacturer, chemistry, dates and usage. Share only with people you trust.

## Troubleshooting

If Windows cannot generate a report, check for a detected battery or open an existing XML report. Try a shorter report if the 24 MiB file limit is exceeded. Dashes and dots mean unavailable readings. The Report guide lists skipped records and long gaps. Missing nights need local timestamps, charge values and unplugged intervals fully inside the chosen hours.

## Limitations

Requires Windows 10 or 11 with battery reporting for generation. Firmware, policy, Windows retention and the report schema affect coverage. Windows may aggregate several days or weeks. Relative capacity units need not be mWh. Records are estimates, not a hardware diagnosis, a runtime forecast or proof of a particular drain cause.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

From Hub or a shortcut, `Battery.exe --handoff "C:\Example\Battery.xml"` uses the same import flow as a drop. Open a Windows battery XML report or a Battery JSON export. This does not generate a report.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Battery.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyBattery.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Battery.exe` in the build output. Keep `rusty-battery-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use current stable Rust MSVC, Visual Studio C++ build tools and the Windows SDK. Run `cargo test --locked` for synthetic report tests and `.\release.ps1` from the repository root for a release build.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
