# Windows Vulkan capture diagnostic (F244)

Run on the affected RTX 5080 PC with the AMD integrated driver installed
and on another Windows PC that supports Vulkan and DX12. Use the same
executable on both. Keep the installed drivers and adapters enabled.
Run this separately from presentation or driver recovery tests.

From the unpacked diagnostics directory in PowerShell, run

```powershell
.\check-vulkan-loader.ps1 -CaptureExe .\capture.exe -Adapter NVIDIA -Trials 20
```

From a Windows checkout, `.\scripts\check-vulkan-loader.ps1 -Adapter NVIDIA`
builds the capture integration test once. Use a case-sensitive fragment of
the expected adapter name on each PC. The name is a requirement, not a
device selector. Check the first logs for the actual GPU and driver. A
different name, CPU device or wrong backend fails the test. A change of
vendor/device ID across successful tests or processes invalidates the
comparison. Two identical cards can share those IDs.

Each trial starts fresh processes. The defaults are 20 trials (1–100),
8 parallel test threads (`-Threads` 2–64), and a 90-second timeout per
process (`-TimeoutSeconds` 1–300). Each child gets `VK_LOADER_DEBUG=error,warn`
and no inherited driver file or driver selection overrides.

| Case | Work |
| --- | --- |
| vk-parallel | Full capture suite on Vulkan |
| vk-serial | Same suite with one test thread |
| dx12-parallel | Same parallel suite on DX12 |
| vk-probe | One host-owned device test on Vulkan while vk-load runs |
| vk-load | Full parallel Vulkan suite in its own process |

The probe starts while the load process is live. This checks process
overlap only. Discard `no-overlap` trials. In the probe's stderr, locate
warnings between `Instance::new`, `request_adapter`, `request_device` and
`device ready`. These markers bracket a single test. Loader messages in
the parallel suite can interleave across threads. An AMD extension warning
in a passing run also matters when evaluating whether it predicts failure.

Keep each PC's new output directory (`-OutputDir` chooses the path).
`run.json` records the PC name, OS, binary hash and settings. `trials.csv`
records each process result, adapter IDs, exit code, and presence of the
original AMD extension warning. Logs save the first and last 32 Ki
characters per stream when truncated. The script returns 1 if any result
did not pass. Inspect logs for setup errors before counting failures.
Report failed processes over attempted processes per case and machine,
including the driver versions and the last probe marker before each
failure. Separate timeouts and invalid runs. Keep the two concurrent
processes in separate counts. A clean run alone cannot rule out an
intermittent loader fault.
