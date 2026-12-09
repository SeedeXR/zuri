# The engines' GPU compositor on D3D, Vulkan and OpenGL

The plan for turning on Unity's `ZuriCompositor` and Unreal's `Zuri::DrawStream` beyond Metal:
what is known, what each API changes, the code that turns each one on, and the tests that
would prove it. Written 2026-12-09, when only Metal had been tried (this Mac has no other
API: macOS has no D3D, its OpenGL is frozen at 4.1, and Vulkan is MoltenVK over Metal).

## Known (observed 2026-12-09)

**Unity compiles both shaders for every API on this Mac.** `ShaderData.Pass.CompileVariant`
compiles for platforms without their device or build module. Results, both passes, both stages:

| API (build target) | Compositor | Present |
|---|---|---|
| Metal (macOS) | compiles | compiles |
| D3D11 (Windows 64) | compiles | compiles |
| Vulkan (Windows 64; Android by hand) | **refused**, then fixed: compiles | compiles |
| OpenGL Core (Linux 64) | compiles | compiles |
| GLES 3 (Android, by hand) | compiles | compiles |

- **What Vulkan refused:** `glslang: 'paint' : nameless block contains a member that already has a name at global scope`.
  - The cause: naga names the constant buffer after the WGSL variable, `cbuffer paint { float4 paint[9]; }`.
  - The fix: Unity's wrapper renames it to `ZuriPaint` (`crates/zuri-import/tests/compositor.rs`), and `ZuriCompositor.cs` binds `ZuriPaint`.
  - Unreal's `.usf` has no cbuffer (a loose `float4 paint[9]`), so the fix doesn't apply there.
  - `Compositor_CompilesForEachGraphicsApi` (EditMode) holds every row but the Android ones, which need Unity's Android module (installed here, run once by hand on 2026-12-09). Its mutation check: the old name failed with the same glslang message.
- **Rows on GL:** read from the GLSL that Unity's HLSLcc wrote for OpenGL Core:
  - The vertex stage writes `gl_Position.y = ... * paint[8].w`. That is `y_clip`, which `ZuriCompositor.cs` sets to -1 where `!SystemInfo.graphicsUVStartsAtTop`.
  - The fragment stage reads `gl_FragCoord` unflipped (`hlslcc_FragCoord = vec4(gl_FragCoord.xyz, ...)`).
  - So on GL the frame's top lands in memory row 0, and the fragment's row agrees with it. That is the same layout as Metal and D3D.
  - The present pass copies pixel for pixel (`_Frame.Load(position.xy)`), so the texture's rows still run top to bottom, and the existing "sample with a flipped V" holds.
  - All of this is inferred from the code. No pixel has been seen on GL.
- **Instances:** the vertex stage adds `gl_InstanceID` / `SV_InstanceID` to `paint.first`. Unity's `DrawProcedural` and Unreal's `DrawPrimitive` start at instance 0, so the D3D rule that `SV_InstanceID` excludes the base instance doesn't matter here.
- **Constant buffer at an offset:** this needs D3D11.1 or later, Vulkan or GL 4.3. It is already checked at run time by `SystemInfo.supportsSetConstantBuffer` and `constantBufferOffsetAlignment`.

**Unreal: nothing tried off Metal.**
- This Mac's UE 5.8 has `VulkanShaderFormat` and `ShaderFormatOpenGL` (Android ES 3.1), but no D3D shader format.
- The plugin asks for SM5 (`IsFeatureLevelSupported(GMaxRHIShaderPlatform, SM5)`), so ES 3.1 (Android GL, mobile Vulkan) already falls back to the CPU.
- That every Unreal RHI's target has its first row at the top is Unreal's convention (it flips for Vulkan and GL itself). It has not been seen here.

## What turns each one on

**Unity (D3D11, D3D12, Vulkan, OpenGL Core):** one line in each shader.

```text
// crates/zuri-import/tests/compositor.rs (writes ZuriCompositor.shader; ZURI_BLESS=1)
-        #pragma only_renderers metal
+        #pragma only_renderers metal d3d11 vulkan glcore
// integrations/unity/Runtime/Resources/ZuriPresent.shader
-            #pragma only_renderers metal
+            #pragma only_renderers metal d3d11 vulkan glcore
```

- `ZuriCompositor.Supported` already turns on wherever `shader.isSupported` is true, so no C# changes.
- Then reword "Metal so far" in the `gpu` tooltip (`ZuriPlayer.cs`), `Supported`'s summary, the README and the CHANGELOG.
- Add an API to the pragma only after its pixel tests pass on it (below). `d3d11` covers D3D12 in Unity's pragma naming.
- Leave out `gles3` (mobile) until a device is tried: `#pragma target 4.5` there needs ES 3.1, and the shaders have not been run on mobile GPUs.

**Unreal (D3D12, D3D11, Vulkan SM5):** no code change is expected.
- The global shaders compile for whatever RHI runs.
- If an RHI renders rows upside down, the place to fix it is `P[35]` (`y_clip`) in `ZuriCompositor.cpp: Draw`. It is 1 today, assuming the convention above. Set it to -1 for that RHI (by `GDynamicRHI->GetName()` or the shader platform), the way Unity's code reads `graphicsUVStartsAtTop`.
- Desktop OpenGL is gone in UE5, so there is nothing to do for it.

## Proof code

**Compile check (this Mac, every API):** already committed as `Compositor_CompilesForEachGraphicsApi`. Its core, for another API by hand or to read the GLSL a platform gets:

```csharp
var pass = ShaderUtil.GetShaderData(shader).GetSubshader(0).GetPass(0);
var r = pass.CompileVariant(ShaderType.Vertex, new string[0], ShaderCompilerPlatform.Vulkan, BuildTarget.Android);
// r.Success, r.Messages[i].message; r.ShaderData is the GLSL text on GL, so it can be read:
// strings ZuriCompositor-OpenGLCore-Vertex.bin | grep 'gl_FragCoord\|gl_Position'
```

**Which API drew:**
- The PlayMode tests already log `device=<SystemInfo.graphicsDeviceType>`, and the gate prints it (`verify-engines.sh` greps `device=`).
- For a forced run, make the gate fail unless that line names the forced API. Otherwise a `-force-vulkan` run that quietly fell back would pass as Metal.
- The EditMode compositor test logs nothing: add the same line there.

## Ideal tests

The tests are the ones that exist today. Each one is run under each API, and none needs changing.

| Engine | Tests (all must pass, no skips) | Per-API run |
|---|---|---|
| Unity | EditMode `Compositor_DrawsAFrameAsTheCpuRendersIt`; PlayMode `Player_DrawsOnTheGpuAsTheCpuRenders`, `RawImage_ShowsTheArtboardsColorsDrawnOnTheGpu`, in Gamma and Linear | `Unity -batchmode -runTests ... -force-d3d11` / `-force-d3d12` / `-force-vulkan` / `-force-glcore` |
| Unreal | `Zuri.Compositor` (within 2 levels), then the whole `Zuri` set | `UnrealEditor-Cmd ... -ExecCmds="Automation RunTests Zuri; Quit" -dx12` / `-d3d11` / `-vulkan` |

**Pass criteria (each API):**
- Every byte is within 2 levels of the CPU's: the same tolerance as on Metal.
- The texture's first row is the frame's top. The existing tests check this with a top-only color.
- The gate's log names the API that ran.
- In Unity, a Linear project's RawImage shows the artboard's own colors.

**Where to run them:**
- **Ideal:** a Windows PC with a GPU runs D3D11, D3D12 and Vulkan for both engines. A Linux PC runs Vulkan and OpenGL Core in Unity, and Vulkan in Unreal. Run `scripts/verify-engines.sh` with `UNITY_ARGS` / `UNREAL_ARGS` passing the flags above. That variable doesn't exist yet: add it when there is such a machine.
- **CI without a GPU:**
  - A GitHub Windows runner gives D3D11 through WARP (Microsoft's software D3D).
  - On a Linux runner, `mesa-vulkan-drivers` (lavapipe) and llvmpipe under `xvfb-run` give Vulkan and OpenGL in software.
  - That proves correctness, not speed.
  - Unity there needs a license activated in CI (`UNITY_LICENSE` secret, the owner's account: the owner's decision).
  - Unreal needs its editor on the runner: a self-hosted runner, since there is no package to download.
- **Not a test:** a Windows VM on this Mac (Parallels) translates D3D11 to Metal. It shows that the API calls are accepted, but not how a real D3D driver behaves.
