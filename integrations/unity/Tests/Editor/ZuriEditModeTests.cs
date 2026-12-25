using System.Collections;
using System.Collections.Generic;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.EventSystems;
using UnityEngine.TestTools;
using UnityEngine.UI;

namespace Zuri.Tests
{
    /// <summary>
    /// Drives the package end to end in the editor: .zur import, the native plugin, ZuriPlayer's
    /// texture, pointer mapping and events. The fixtures are built by scripts/build-unity-plugins.sh.
    /// </summary>
    public sealed class ZuriEditModeTests
    {
        const string Fixtures = "Packages/com.seedexr.zuri/Tests/Editor/";

        static readonly Color32 Blue = new Color32(0x4f, 0x7c, 0xff, 0xff);
        static readonly Color32 Pink = new Color32(0xff, 0x33, 0x66, 0xff);

        readonly List<Object> _created = new List<Object>();

        [TearDown]
        public void DestroyCreatedObjects()
        {
            foreach (Object created in _created)
            {
                Object.DestroyImmediate(created);
            }
            _created.Clear();
        }

        // Tests~/Fixtures/flac.json: examples/assets/click.wav made FLAC (1,323 samples of 16-bit
        // mono at 22,050 Hz): Zuri's library decodes it, at once.
        [Test]
        public void Asset_DecodesFlac()
        {
            ZuriAsset asset = Load("flac.zur");
            AudioClip clip = asset.GetSound(asset.File.SoundId(0));
            Assert.IsNotNull(clip, "the FLAC was decoded");
            Assert.AreEqual((1323, 1, 22050), (clip.samples, clip.channels, clip.frequency));
            var samples = new float[clip.samples];
            Assert.IsTrue(clip.GetData(samples, 0));
            Assert.That(System.Linq.Enumerable.Max(samples) > 0.1f, "a click, not silence");
        }

        [Test]
        public void Importer_DescribesTheArtboards()
        {
            ZuriAsset asset = Load("button.zur");

            Assert.AreEqual(1, asset.Artboards.Count);
            ZuriArtboardInfo artboard = asset.Artboards[0];
            Assert.AreEqual("Button", artboard.Name);
            Assert.AreEqual(new Vector2(320f, 160f), new Vector2(artboard.Width, artboard.Height));
            CollectionAssert.AreEqual(new[] { "idle", "hover", "press", "tick", "untick" }, artboard.Animations);
            CollectionAssert.AreEqual(new[] { "Button" }, artboard.StateMachines);
            Assert.AreEqual(5, artboard.Properties.Length);
            Assert.AreEqual("accent", artboard.Properties[3].Name);
            Assert.AreEqual(ZuriPropertyType.Color, artboard.Properties[3].Type);
        }

        [Test]
        public void ComponentsAndAssets_CarryTheLogo()
        {
            // The icon the editor shows for an object is the one its class names (the brand's logo),
            // which is in the package: a path that led nowhere would leave Unity's own icon.
            var logo = AssetDatabase.LoadAssetAtPath<Texture2D>("Packages/com.seedexr.zuri/Editor/Icons/Zuri.png");
            Assert.IsNotNull(logo, "the logo is not in the package");
            var view = new GameObject("View", typeof(RawImage), typeof(ZuriPlayer), typeof(ZuriRawImage));
            _created.Add(view);
            var asset = ScriptableObject.CreateInstance<ZuriAsset>();
            _created.Add(asset);
            foreach (Object shown in new Object[] { view.GetComponent<ZuriPlayer>(), view.GetComponent<ZuriRawImage>(), asset })
            {
                Assert.AreSame(logo, AssetPreview.GetMiniThumbnail(shown), shown.GetType().Name);
            }
        }

        [Test]
        public void Create_RejectsGarbageWithTheRuntimesMessage()
        {
            var error = Assert.Throws<ZuriException>(() => ZuriAsset.Create(new byte[] { 1, 2, 3, 4 }));
            StringAssert.Contains("ZURI", error.Message);
        }

        [Test]
        public void Player_RendersTheFirstFrameIntoItsTexture()
        {
            ZuriPlayer player = Play("button.zur");

            Assert.AreEqual(320, player.Texture.width);
            Assert.AreEqual(160, player.Texture.height);
            Assert.AreEqual(TextureFormat.RGBA32, ((Texture2D)player.Texture).format);
            Assert.AreEqual(Blue, Pixel(player, 100, 80));
            Assert.AreEqual(new Color32(0x0f, 0x12, 0x20, 0xff), Pixel(player, 2, 2), "the artboard's own fill");
        }

        [Test]
        public void Player_ScalesItsResolution()
        {
            ZuriPlayer player = Play("button.zur", scale: 2f);

            Assert.AreEqual(640, player.Texture.width);
            Assert.AreEqual(320, player.Texture.height);
            Assert.AreEqual(Blue, Pixel(player, 200, 160));
        }

        [Test]
        public void Player_AlignsTheArtboardInALargerTexture()
        {
            ZuriPlayer player = Play("button.zur");
            var serialized = new SerializedObject(player);
            serialized.FindProperty("fit").intValue = (int)ZuriFit.None;
            serialized.FindProperty("alignment").intValue = (int)ZuriAlignment.BottomRight;
            serialized.FindProperty("resolution").vector2IntValue = new Vector2Int(640, 320);
            serialized.ApplyModifiedPropertiesWithoutUndo();
            player.Rebuild();

            Assert.AreEqual(0, Pixel(player, 100, 80).a, "nothing is drawn in the top-left quadrant");
            Assert.AreEqual(Blue, Pixel(player, 320 + 100, 160 + 80), "the artboard sits in the bottom-right quadrant");
        }

        [Test]
        public void Player_StopsRenderingOnceIdle()
        {
            ZuriPlayer player = Play("button.zur");

            bool redrawn = true;
            for (int i = 0; i < 30; i++)
            {
                redrawn = player.Tick(1f / 60f);
            }

            Assert.IsFalse(redrawn);
        }

        [Test]
        public void Player_ClickCountsAndRaisesTheEvent()
        {
            ZuriPlayer player = Play("button.zur");
            var events = new List<string>();
            player.OnEvent.AddListener(events.Add);

            player.Pointer(ZuriPointerEvent.Move, new Vector2(160f, 80f));
            player.Pointer(ZuriPointerEvent.Down, new Vector2(160f, 80f));
            player.Pointer(ZuriPointerEvent.Up, new Vector2(160f, 80f));

            Assert.IsTrue(player.Tick(1f / 60f), "the click should wake the player");
            Assert.AreEqual(1f, player.GetNumber("clicks"));
            CollectionAssert.AreEqual(new[] { "clicked" }, events);
        }

        [Test]
        public void Player_RunsScriptsAndLogsWhatTheySay()
        {
            // script.zur doubles `n` (3) through a Luau converter that prints what it got; `out` reads it back.
            LogAssert.Expect(LogType.Warning, new System.Text.RegularExpressions.Regex("print: got\t3"));
            ZuriPlayer player = Play("script.zur");
            player.Tick(0f);
            Assert.AreEqual(6f, player.GetNumber("out"));
        }

        [Test]
        public void File_SaysWhichScriptsRun()
        {
            // An asset's trusted keys may have an empty row or a key with a space round it: the
            // file loads all the same, and a row that is no key is said.
            ZuriAsset asset = Load("script.zur");
            var settings = new SerializedObject(asset);
            SerializedProperty keys = settings.FindProperty("trustedScriptKeys");
            keys.arraySize = 3;
            keys.GetArrayElementAtIndex(0).stringValue = "";
            keys.GetArrayElementAtIndex(1).stringValue = " " + new string('b', 64) + "\n";
            keys.GetArrayElementAtIndex(2).stringValue = "nope";
            settings.ApplyModifiedPropertiesWithoutUndo();
            LogAssert.Expect(LogType.Warning, new System.Text.RegularExpressions.Regex("trusted script key is 64 hex digits, not 'nope'"));
            ZuriFile file = asset.File;
            // Off, the value goes on as it is; signed only, this unsigned one does not run.
            Assert.Throws<System.ArgumentException>(() => file.TrustScriptKey("nope"));
            Assert.Throws<System.ArgumentException>(() => file.SetScriptLimits(0, 0, 64));
            file.SetScriptLimits(50, 4, 32);
            file.SetScriptLimits(200, 0, 64);
            file.TrustScriptKey(new string('a', 64));
            try
            {
                foreach (var (scripts, said) in new[] { (ZuriScripts.Off, "scripts are off"), (ZuriScripts.Signed, "not signed") })
                {
                    file.SetScripts(scripts);
                    using (ZuriInstance instance = file.CreateInstance())
                    {
                        instance.Advance(0f);
                        Assert.AreEqual(3f, instance.GetNumber("out"), scripts.ToString());
                        var messages = new List<string>();
                        instance.PollScriptMessages(messages);
                        Assert.IsTrue(messages.Exists(m => m.Contains(said)), string.Join("; ", messages));
                    }
                }
            }
            finally
            {
                // The asset's file is shared by the other tests.
                file.SetScripts(ZuriScripts.Source);
                keys.arraySize = 0;
                settings.ApplyModifiedPropertiesWithoutUndo();
            }
        }

        [Test]
        public void Player_SaysWhichNestedArtboardReportedAnEvent()
        {
            // enum.zur nests a Row as "fed" and another as "also": each reports "went" when its trigger is fired.
            ZuriPlayer player = Play("enum.zur");
            var told = new List<string>();
            player.OnEvent.AddListener(name =>
            {
                told.Add(name + " from " + player.EventSource);
                // A handler that stops the player does not take the rest of the frame's events with it.
                player.enabled = false;
            });
            Assert.IsTrue(player.Fire("fed/go") && player.Fire("also/go"));
            player.Tick(0f);
            CollectionAssert.AreEqual(new[] { "went from fed/0", "went from also/0" }, told);
            Assert.AreEqual("", player.EventSource, "between events there is none");
        }

        [Test]
        public void Player_EnterKeyCountsAndRaisesTheEvent()
        {
            ZuriPlayer player = Play("button.zur");
            var events = new List<string>();
            player.OnEvent.AddListener(events.Add);
            player.Tick(1f); // settle, so that a redraw can only come from the key

            Assert.IsFalse(player.Key("q", true), "no listener for q");
            Assert.IsFalse(player.Key("Enter", false), "no listener for Enter going up");
            Assert.IsFalse(player.Key(null, true));
            Assert.IsFalse(player.Tick(1f / 60f), "those keys should not wake the player");
            Assert.AreEqual(0f, player.GetNumber("clicks"));

            Assert.IsTrue(player.Key(ZuriPlayer.KeyName(KeyCode.Return), true));
            Assert.AreEqual(1f, player.GetNumber("clicks"));
            Assert.IsTrue(player.Tick(1f / 60f), "the key should wake the player");
            CollectionAssert.AreEqual(new[] { "clicked" }, events);
        }

        [Test]
        public void Player_FocusGoesRoundByTabAndKeysFollowIt()
        {
            // focus.zur: a and b can have focus; Enter, heard on b alone, adds 1 to n.
            ZuriPlayer player = Play("focus.zur");
            Assert.AreEqual("", player.Focused());
            Assert.IsTrue(player.FocusNext() && player.Focused() == "a");
            Assert.IsFalse(player.Key("Enter", true), "Enter is b's");
            Assert.IsTrue(player.FocusNext() && player.Focused() == "b");
            Assert.IsTrue(player.Key("Enter", true));
            Assert.AreEqual(1f, player.GetNumber("n"));
            Assert.IsFalse(player.FocusNext(), "past the last the focus leaves the scene");
            Assert.AreEqual("", player.Focused());
            Assert.IsTrue(player.FocusNext(true) && player.Focused() == "b");
            Assert.IsFalse(player.FocusToward(1f, 0f), "nothing is to the right of b (both are at the origin)");
            Assert.IsTrue(player.Focus("a") && !player.Focus("nope") && player.Focus(null));
            Assert.AreEqual("", player.Focused());
        }

        [Test]
        public void Player_TypesIntoATextInput()
        {
            // typing.zur: `field`, a TextInput with a Focus.
            ZuriPlayer player = Play("typing.zur");
            Assert.IsFalse(player.Typing || player.TypeText("x") || player.TryGetCaret(out _, out _, out _));
            Assert.IsTrue(player.Focus("field") && player.Typing);
            Assert.IsTrue(player.TypeText("hi"));
            player.Tick(0f);
            // (The field's font is a Devanagari subset: "hi" has no glyphs there and takes no room.)
            Assert.IsTrue(player.TryGetCaret(out float x, out float y, out float height) && x >= 5f && y >= 5f && height > 10f, "the caret, in the field: " + x + ", " + y + ", " + height);
            Assert.IsTrue(player.EditKey("ArrowLeft", 1), "Shift and an arrow select");
            Assert.IsFalse(player.EditKey("Tab", 0), "Tab is not the input's");
            Assert.AreEqual("i", player.SelectedText());
        }

        [Test]
        public void Player_HearsAGamepad()
        {
            // gamepad.zur (examples/gamepad.json): the left stick across into `x` while `pad` has the focus.
            ZuriPlayer player = Play("gamepad.zur");
            Assert.IsTrue(player.Focus("pad"));
            Assert.IsFalse(player.GamepadUpdate(1, new[] { true }, new uint[] { 0 }, new[] { 0.5f }), "a gamepad that never came");
            player.GamepadConnected(1, true, new float[17], new float[6]);
            Assert.IsTrue(player.GamepadUpdate(1, new[] { true }, new uint[] { 0 }, new[] { -0.5f }));
            Assert.IsFalse(player.GamepadUpdate(1, new[] { false }, new uint[] { 3 }, new[] { 1f }), "a button none hears");
            player.Tick(0f);
            Assert.AreEqual(-0.5f, player.GetNumber("x"));
            player.GamepadDisconnected(1);
            Assert.IsFalse(player.GamepadUpdate(1, new[] { true }, new uint[] { 0 }, new[] { 0.5f }));
        }

        [Test]
        public void KeyName_NamesKeysAsTheWebDoes()
        {
            var names = new Dictionary<KeyCode, string>
            {
                { KeyCode.Return, "Enter" }, { KeyCode.KeypadEnter, "Enter" }, { KeyCode.Escape, "Escape" },
                { KeyCode.Tab, "Tab" }, { KeyCode.Space, " " }, { KeyCode.Backspace, "Backspace" },
                { KeyCode.Delete, "Delete" }, { KeyCode.LeftArrow, "ArrowLeft" }, { KeyCode.RightArrow, "ArrowRight" },
                { KeyCode.UpArrow, "ArrowUp" }, { KeyCode.DownArrow, "ArrowDown" }, { KeyCode.Home, "Home" },
                { KeyCode.End, "End" }, { KeyCode.PageUp, "PageUp" }, { KeyCode.PageDown, "PageDown" },
            };
            foreach (KeyCode code in System.Enum.GetValues(typeof(KeyCode)))
            {
                names.TryGetValue(code, out string expected);
                Assert.AreEqual(expected, ZuriPlayer.KeyName(code), code.ToString());
            }
        }

        [Test]
        public void Player_SetColorRecolorsTheButton()
        {
            ZuriPlayer player = Play("button.zur");

            Assert.IsTrue(player.SetColor("accent", Pink));
            Assert.IsFalse(player.SetColor("missing", Pink));
            Assert.IsTrue(player.Tick(0f));

            Assert.AreEqual(Pink, player.GetColor("accent"));
            Assert.AreEqual(Pink, Pixel(player, 100, 80));
        }

        [Test]
        public void Instance_ReportsDeclaredEventsLayerStatesAndObjectProperties()
        {
            ZuriInstance instance = Play("button.zur").Instance;

            CollectionAssert.AreEqual(new[] { "clicked" }, instance.DeclaredEvents);
            // The player started the state machine: every layer is in a state and there is no timeline to seek.
            Assert.IsNotEmpty(instance.LayerStates);
            Assert.AreNotEqual(uint.MaxValue, instance.LayerStates[0]);
            Assert.IsFalse(instance.Seek(1f));

            // Object ids are file indices; schema property key 3 is "x".
            uint shape = 0;
            float x = 0f;
            while (shape < 1000 && !instance.TryGetProperty(shape, 3, out x))
            {
                shape++;
            }
            Assert.AreEqual(160f, x);
            Assert.IsFalse(instance.TryGetPropertyColor(shape, 3, out _), "x is not a color");
            Assert.IsFalse(instance.TryGetProperty(uint.MaxValue, 3, out _));

            Assert.IsTrue(instance.PlayAnimation("idle"));
            Assert.IsTrue(instance.Seek(0.5f));
            Assert.IsEmpty(instance.LayerStates);
        }

        [Test]
        public void EnumProperties_AreSetAndReadByPositionAndByName()
        {
            // The fixture has one enum property, "mode", with the Options idle, busy and done, set to busy.
            ZuriProperty mode = Load("enum.zur").Artboards[0].Properties[0];
            Assert.AreEqual("mode", mode.Name);
            Assert.AreEqual(ZuriPropertyType.Enum, mode.Type);
            CollectionAssert.AreEqual(new[] { "idle", "busy", "done" }, mode.Options);

            ZuriPlayer player = Play("enum.zur");
            CollectionAssert.AreEqual(mode.Options, player.Instance.Properties[0].Options);
            Assert.AreEqual(1f, player.GetNumber("mode"));
            Assert.AreEqual("busy", player.GetString("mode"));
            Assert.IsTrue(player.SetString("mode", "done"));
            Assert.AreEqual(2f, player.GetNumber("mode"));
            Assert.IsTrue(player.SetNumber("mode", 0f));
            Assert.AreEqual("idle", player.GetString("mode"));
            Assert.IsFalse(player.SetString("mode", "nope"), "a name that is not an Option");
            Assert.AreEqual("idle", player.GetString("mode"));
        }

        // The compositor's shaders draw on Metal alone (their only_renderers) until the others are
        // seen to draw; each compiles for them now, so that turning one on is that line. Vulkan's
        // refused a block and a member of one name (2026-12-09). See memory/engine_graphics_apis.md.
        [Test]
        public void Compositor_CompilesForEachGraphicsApi()
        {
            var apis = new[]
            {
                (UnityEditor.Rendering.ShaderCompilerPlatform.D3D, BuildTarget.StandaloneWindows64),
                (UnityEditor.Rendering.ShaderCompilerPlatform.Vulkan, BuildTarget.StandaloneWindows64),
                (UnityEditor.Rendering.ShaderCompilerPlatform.OpenGLCore, BuildTarget.StandaloneLinux64),
                (UnityEditor.Rendering.ShaderCompilerPlatform.Metal, BuildTarget.StandaloneOSX),
            };
            foreach (string name in new[] { "ZuriCompositor", "ZuriPresent", "ZuriModel" })
            {
                string source = System.IO.File.ReadAllText($"Packages/com.seedexr.zuri/Runtime/Resources/{name}.shader");
                StringAssert.Contains("#pragma only_renderers metal", source);
                // (Named apart, so the real one, loaded beside it, keeps its name.)
                source = source.Replace("Shader \"Hidden/Zuri/", "Shader \"Hidden/Zuri/CompileCheck/").Replace("#pragma only_renderers metal", "#pragma only_renderers metal d3d11 vulkan glcore");
                Shader shader = ShaderUtil.CreateShaderAsset(source, false);
                StringAssert.StartsWith("Hidden/Zuri/CompileCheck/", shader.name);
                try
                {
                    ShaderData.Subshader subshader = ShaderUtil.GetShaderData(shader).GetSubshader(0);
                    for (int pass = 0; pass < subshader.PassCount; pass++)
                    {
                        foreach (var (api, target) in apis)
                        {
                            foreach (var stage in new[] { UnityEditor.Rendering.ShaderType.Vertex, UnityEditor.Rendering.ShaderType.Fragment })
                            {
                                ShaderData.VariantCompileInfo compiled = subshader.GetPass(pass).CompileVariant(stage, new string[0], api, target);
                                Assert.IsTrue(compiled.Success, $"{name} pass {pass} {stage} for {api}: " + string.Join(" | ", System.Linq.Enumerable.Select(compiled.Messages, m => m.message)));
                            }
                        }
                    }
                }
                finally
                {
                    Object.DestroyImmediate(shader);
                }
            }
        }

        // Tests~/Fixtures/composite.json: every blend mode over a gradient, a nine-sliced image and
        // one stretched and seen through, at 1.5 times. The GPU compositor draws its stream as the
        // CPU renders it, within 2 levels, its first row the frame's top.
        [Test]
        public void Compositor_DrawsAFrameAsTheCpuRendersIt()
        {
            Assume.That(ZuriCompositor.Supported, "a GPU the compositor draws with");
            ZuriAsset asset = Load("composite.zur");
            using ZuriInstance instance = asset.File.CreateInstance();
            instance.Advance(0f);
            const int width = 240, height = 135;
            var cpu = new byte[width * height * 4];
            instance.Render(cpu, width, height, premultiplied: true);

            var target = new RenderTexture(width, height, 0, UnityEngine.Experimental.Rendering.GraphicsFormat.R8G8B8A8_UNorm);
            _created.Add(target);
            target.Create();
            using var compositor = new ZuriCompositor();
            Assert.IsTrue(compositor.Draw(instance.Record(width, height), target));
            var read = UnityEngine.Rendering.AsyncGPUReadback.Request(target, 0, TextureFormat.RGBA32);
            read.WaitForCompletion();
            Assert.IsFalse(read.hasError);
            byte[] gpu = read.GetData<byte>().ToArray();

            // (How far apart at the most, the GPU's rows as they are and turned over: the first says
            // which way up it is.)
            int Farthest(bool over)
            {
                int most = 0;
                for (int y = 0; y < height; y++)
                {
                    int from = (over ? height - 1 - y : y) * width * 4;
                    for (int i = 0; i < width * 4; i++)
                    {
                        most = System.Math.Max(most, System.Math.Abs(gpu[from + i] - cpu[y * width * 4 + i]));
                    }
                }
                return most;
            }
            (int upright, int over) = (Farthest(false), Farthest(true));
            Assert.LessOrEqual(upright, 2, $"the GPU's frame is the CPU's within 2 levels, its first row the top (turned over it is {over} off)");
        }

        [Test]
        public void ImageAssets_AreDecodedTheRightWayUp()
        {
            // The fixture stretches a 2 x 2 image, red over blue, across a 64 x 64 artboard.
            ZuriPlayer player = Play("image.zur");

            Assert.AreEqual(new Color32(255, 0, 0, 255), Pixel(player, 32, 8));
            Assert.AreEqual(new Color32(0, 0, 255, 255), Pixel(player, 32, 56));
        }

        [Test]
        public void RenderPreview_IsUprightForUnity()
        {
            Texture2D preview = Load("image.zur").RenderPreview(64, 64);
            _created.Add(preview);

            // Unity's y points up: the red half is at the top.
            Assert.AreEqual(new Color32(255, 0, 0, 255), (Color32)preview.GetPixel(32, 56));
            Assert.AreEqual(new Color32(0, 0, 255, 255), (Color32)preview.GetPixel(32, 8));
        }

        [Test]
        public void RawImage_ShowsTheTextureFlippedAndForwardsPointerEvents()
        {
            var canvas = new GameObject("Canvas", typeof(Canvas));
            _created.Add(canvas);
            canvas.GetComponent<Canvas>().renderMode = RenderMode.ScreenSpaceOverlay;
            var view = new GameObject("View", typeof(RawImage), typeof(ZuriPlayer), typeof(ZuriRawImage));
            view.transform.SetParent(canvas.transform, false);
            var rect = (RectTransform)view.transform;
            rect.sizeDelta = new Vector2(320f, 160f);
            var player = view.GetComponent<ZuriPlayer>();
            var surface = view.GetComponent<ZuriRawImage>();
            player.Asset = Load("button.zur");

            Assert.AreSame(player.Texture, view.GetComponent<RawImage>().texture);
            Assert.AreEqual(new Rect(0f, 1f, 1f, -1f), view.GetComponent<RawImage>().uvRect);

            // 60 left of and 40 above the centre of a 320 x 160 rect is texture pixel (100, 40).
            Assert.IsTrue(surface.ScreenToPixel(ScreenPoint(rect, new Vector2(-60f, 40f)), null, out Vector2 pixel));
            Assert.AreEqual(100f, pixel.x, 0.01f);
            Assert.AreEqual(40f, pixel.y, 0.01f);

            var pointer = new PointerEventData(null) { position = ScreenPoint(rect, Vector2.zero) };
            surface.OnPointerEnter(pointer);
            Assert.IsTrue(player.GetBool("hover"));
            surface.OnPointerDown(pointer);
            surface.OnPointerUp(pointer);
            Assert.AreEqual(1f, player.GetNumber("clicks"));
            surface.OnPointerExit(pointer);
            Assert.IsFalse(player.GetBool("hover"));
        }

        [Test]
        public void Quad_MapsScreenPositionsThroughTheCamera()
        {
            var cameraObject = new GameObject("Camera", typeof(Camera));
            _created.Add(cameraObject);
            cameraObject.transform.position = new Vector3(0f, 0f, -5f);
            var camera = cameraObject.GetComponent<Camera>();

            ZuriPlayer player = Play("button.zur");
            player.gameObject.AddComponent<MeshRenderer>();
            player.transform.localScale = new Vector3(2f, 1f, 1f);
            var quad = player.gameObject.AddComponent<ZuriQuad>();
            // ZuriQuad does not run in edit mode, so wire the player the way the inspector would.
            var serialized = new SerializedObject(quad);
            serialized.FindProperty("player").objectReferenceValue = player;
            serialized.ApplyModifiedPropertiesWithoutUndo();

            // Local (0.25, 0.25) on a quad spanning -0.5..0.5 is 3/4 right and 3/4 up: pixel (240, 40).
            Vector2 screen = camera.WorldToScreenPoint(player.transform.TransformPoint(new Vector3(0.25f, 0.25f, 0f)));
            Assert.IsTrue(quad.ScreenToPixel(screen, camera, out Vector2 pixel));
            Assert.AreEqual(240f, pixel.x, 0.5f);
            Assert.AreEqual(40f, pixel.y, 0.5f);
        }

        [Test]
        public void NativePlugins_AreEnabledOnlyForThePlatformOfTheirFolder()
        {
            // Plugins/<folder>/...: the editor OS and the one desktop player the library is built for.
            var platforms = new Dictionary<string, (string EditorOs, BuildTarget Player)>
            {
                { "macOS", ("OSX", BuildTarget.StandaloneOSX) },
                { "Linux", ("Linux", BuildTarget.StandaloneLinux64) },
                { "Windows", ("Windows", BuildTarget.StandaloneWindows64) },
            };
            const string plugins = "Packages/com.seedexr.zuri/Plugins/";
            int libraries = 0;
            foreach (PluginImporter importer in PluginImporter.GetAllImporters())
            {
                string path = importer.assetPath;
                if (!path.StartsWith(plugins) || !importer.isNativePlugin)
                {
                    continue;
                }
                // Only the desktop folders: a mobile library has targets of its own.
                if (!platforms.TryGetValue(path.Substring(plugins.Length).Split('/')[0], out (string EditorOs, BuildTarget Player) want))
                {
                    continue;
                }
                libraries++;
                (string editorOs, BuildTarget player) = want;
                Assert.IsFalse(importer.GetCompatibleWithAnyPlatform(), path);
                Assert.IsTrue(importer.GetCompatibleWithEditor(), path);
                Assert.AreEqual(editorOs, importer.GetEditorData("OS"), path);
                foreach (BuildTarget target in new[] { BuildTarget.StandaloneOSX, BuildTarget.StandaloneWindows, BuildTarget.StandaloneWindows64, BuildTarget.StandaloneLinux64 })
                {
                    Assert.AreEqual(target == player, importer.GetCompatibleWithPlatform(target), path + " for " + target);
                }
            }
            Assert.Greater(libraries, 0, "no native library under " + plugins);
        }

        [Test]
        public void Inspector_DrawsAndItsFireButtonFiresTheTrigger()
        {
            if (SystemInfo.graphicsDeviceType == UnityEngine.Rendering.GraphicsDeviceType.Null)
            {
                Assert.Ignore("Editor windows need a graphics device: run Unity without -nographics.");
            }
            ZuriPlayer player = Play("button.zur");
            // The state machine dropdown is only drawn when Playback is not Auto.
            var serialized = new SerializedObject(player);
            serialized.FindProperty("playback").intValue = (int)ZuriPlayback.StateMachine;
            serialized.ApplyModifiedPropertiesWithoutUndo();
            player.Rebuild();
            Texture texture = player.Texture;
            var events = new List<string>();
            player.OnEvent.AddListener(events.Add);

            UnityEditor.Editor inspector = UnityEditor.Editor.CreateEditor(player);
            _created.Add(inspector);
            Assert.AreEqual("Zuri.Editor.ZuriPlayerEditor", inspector.GetType().FullName);
            var window = ScriptableObject.CreateInstance<InspectorHost>();
            window.Inspector = inspector;
            window.wantsMouseMove = true;
            try
            {
                window.Show();
                window.position = new Rect(0f, 0f, 400f, 800f);
                window.SendEvent(new Event { type = EventType.Layout });
                window.SendEvent(new Event { type = EventType.Repaint });
                CollectionAssert.IsSubsetOf(new[] { EventType.Layout, EventType.Repaint }, window.Passes);
                Assert.AreSame(texture, player.Texture, "drawing the inspector should not rebuild the player");

                // The last control is the Fire button of the last view-model property, the trigger "pulse".
                // A sent event's position is relative to the window with its tab bar, OnGUI's is not:
                // a mouse move that hits nothing measures the difference.
                var onFire = new Vector2(window.LastControl.xMax - 8f, window.LastControl.center.y);
                window.SendEvent(new Event { type = EventType.MouseMove, mousePosition = onFire });
                CollectionAssert.Contains(window.Passes, EventType.MouseMove, "the probing mouse move was not delivered to OnGUI, so the click position cannot be corrected");
                onFire += onFire - window.Mouse;
                window.SendEvent(new Event { type = EventType.MouseDown, mousePosition = onFire });
                window.SendEvent(new Event { type = EventType.MouseUp, mousePosition = onFire });
                CollectionAssert.AreEqual(new[] { "clicked" }, events);

                // An enum's live control is a popup of its Options: it draws too.
                window.Inspector = UnityEditor.Editor.CreateEditor(Play("enum.zur"));
                _created.Add(window.Inspector);
                window.Passes.Clear();
                window.SendEvent(new Event { type = EventType.Layout });
                window.SendEvent(new Event { type = EventType.Repaint });
                CollectionAssert.IsSubsetOf(new[] { EventType.Layout, EventType.Repaint }, window.Passes);
            }
            finally
            {
                window.Close();
            }
        }

        [UnityTest]
        public IEnumerator Player_SurvivesEnteringAndLeavingPlayMode()
        {
            const string objectName = "Zuri Play Mode Test";
            new GameObject(objectName).AddComponent<ZuriPlayer>().Asset = Load("button.zur");
            Assert.AreEqual(Blue, Pixel(GameObject.Find(objectName).GetComponent<ZuriPlayer>(), 100, 80));

            // Reloads the domain: native handles are gone and this method's locals are reset.
            yield return new EnterPlayMode();
            ZuriPlayer player = GameObject.Find(objectName).GetComponent<ZuriPlayer>();
            Assert.IsNotNull(player.Instance, "the player did not restart in play mode");
            Assert.AreEqual(Blue, Pixel(player, 100, 80));

            // In play mode the player's own Update drives the frame loop.
            player.Pointer(ZuriPointerEvent.Move, new Vector2(160f, 80f));
            player.Pointer(ZuriPointerEvent.Down, new Vector2(160f, 80f));
            player.Pointer(ZuriPointerEvent.Up, new Vector2(160f, 80f));
            player.SetColor("accent", Pink);
            for (int i = 0; i < 5; i++)
            {
                yield return null;
            }
            player = GameObject.Find(objectName).GetComponent<ZuriPlayer>();
            Assert.AreEqual(1f, player.GetNumber("clicks"));
            Assert.AreEqual(Pink, Pixel(player, 100, 80));

            yield return new ExitPlayMode();
            player = GameObject.Find(objectName).GetComponent<ZuriPlayer>();
            Assert.IsNotNull(player.Instance, "the player did not restart in edit mode");
            Assert.AreEqual(Blue, Pixel(player, 100, 80), "view-model values reset with the scene");
            Object.DestroyImmediate(player.gameObject);
        }

        // An IMGUI context for an inspector: a window whose OnGUI draws it.
        sealed class InspectorHost : EditorWindow
        {
            public UnityEditor.Editor Inspector;
            public Rect LastControl;
            public Vector2 Mouse;
            public readonly List<EventType> Passes = new List<EventType>();

            void OnGUI()
            {
                Passes.Add(Event.current.type);
                if (Event.current.isMouse)
                {
                    Mouse = Event.current.mousePosition;
                }
                Inspector.OnInspectorGUI();
                if (Event.current.type == EventType.Repaint)
                {
                    LastControl = GUILayoutUtility.GetLastRect();
                }
            }
        }

        [Test]
        public void TheImportersScriptSettingsAreTheAssets()
        {
            const string Path = "Assets/ZuriScriptSettings.zur";
            Assert.IsTrue(AssetDatabase.CopyAsset(Fixtures + "script.zur", Path));
            try
            {
                var importer = AssetImporter.GetAtPath(Path);
                var settings = new SerializedObject(importer);
                settings.FindProperty("scripts").intValue = (int)ZuriScripts.Off;
                settings.FindProperty("scriptCallMs").intValue = 7;
                settings.ApplyModifiedPropertiesWithoutUndo();
                importer.SaveAndReimport();
                var asset = AssetDatabase.LoadAssetAtPath<ZuriAsset>(Path);
                Assert.AreEqual(7, new SerializedObject(asset).FindProperty("scriptCallMs").intValue);
                using ZuriInstance instance = asset.File.CreateInstance();
                instance.Advance(0f);
                var messages = new List<string>();
                instance.PollScriptMessages(messages);
                Assert.IsTrue(messages.Exists(m => m.Contains("scripts are off")), string.Join("; ", messages));
            }
            finally
            {
                AssetDatabase.DeleteAsset(Path);
            }
        }

        static ZuriAsset Load(string file)
        {
            var asset = AssetDatabase.LoadAssetAtPath<ZuriAsset>(Fixtures + file);
            Assert.IsNotNull(asset, Fixtures + file + " was not imported as a ZuriAsset");
            return asset;
        }

        ZuriPlayer Play(string file, float scale = 1f)
        {
            var gameObject = new GameObject("Zuri Test");
            _created.Add(gameObject);
            var player = gameObject.AddComponent<ZuriPlayer>();
            if (scale != 1f)
            {
                var serialized = new SerializedObject(player);
                serialized.FindProperty("resolutionScale").floatValue = scale;
                serialized.ApplyModifiedPropertiesWithoutUndo();
            }
            player.Asset = Load(file);
            Assert.IsNotNull(player.Texture, "the player did not start");
            return player;
        }

        // A pixel of the player's texture in Zuri's convention: origin top-left, y down.
        static Color32 Pixel(ZuriPlayer player, int x, int y)
        {
            return ((Texture2D)player.Texture).GetRawTextureData<Color32>()[y * player.Texture.width + x];
        }

        static Vector2 ScreenPoint(RectTransform rect, Vector2 local)
        {
            return RectTransformUtility.WorldToScreenPoint(null, rect.TransformPoint(local));
        }
    }
}
