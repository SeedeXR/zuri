using System;
using System.Collections.Generic;
using System.Linq;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;
using UnityEngine;
using UnityEngine.Events;
using UnityEngine.Experimental.Rendering;

namespace Zuri
{
    /// <summary>What a <see cref="ZuriPlayer"/> plays when it starts.</summary>
    public enum ZuriPlayback
    {
        /// <summary>The first state machine or, if there is none, the first animation.</summary>
        Auto,
        /// <summary>The state machine named by the player (the first one if no name is set).</summary>
        StateMachine,
        /// <summary>The animation named by the player (the first one if no name is set).</summary>
        Animation,
    }

    /// <summary>
    /// Plays one artboard of a <see cref="ZuriAsset"/> into a texture: a <see cref="Texture2D"/> the
    /// CPU renders, or, with <c>gpu</c> on where <see cref="ZuriCompositor.Supported"/>, a
    /// <see cref="RenderTexture"/> the GPU draws (<see cref="ZuriCompositor"/>).
    /// Show the texture with a <see cref="ZuriRawImage"/> (uGUI) or a <see cref="ZuriQuad"/> (world space).
    /// </summary>
    /// <remarks>
    /// <para>Every frame the player advances the instance and renders only if something changed,
    /// so an idle artboard costs one cheap native call per frame.</para>
    /// <para>The texture's rows run top to bottom (Zuri's convention), which is upside down for
    /// Unity. Sample it with a flipped V: UV rect (0, 1, 1, -1), or texture scale (1, -1) and
    /// offset (0, 1). <see cref="ZuriRawImage"/> and <see cref="ZuriQuad"/> do this for you.</para>
    /// <para>In edit mode the player shows the first frame and does not animate.</para>
    /// </remarks>
    [ExecuteAlways]
    [AddComponentMenu("Zuri/Zuri Player")]
    [Icon(ZuriAsset.Icon)]
    public sealed class ZuriPlayer : MonoBehaviour
    {
        // The runtime's limit on a render target's side.
        const int MaxSize = 16384;

        [SerializeField, Tooltip("The .zur file to play.")]
        ZuriAsset asset;

        [SerializeField, Tooltip("Name of the artboard to play. Empty plays the first one.")]
        string artboard = "";

        [SerializeField, Tooltip("What to play when the player starts.")]
        ZuriPlayback playback = ZuriPlayback.Auto;

        [SerializeField, Tooltip("Name of the state machine or animation to play. Empty plays the first one.")]
        string playbackName = "";

        [SerializeField, Tooltip("How the artboard is scaled when the resolution has a different aspect ratio.")]
        ZuriFit fit = ZuriFit.Contain;

        [SerializeField, Tooltip("Where the artboard sits in the room the fit leaves over, or which part shows when it overflows.")]
        ZuriAlignment alignment = ZuriAlignment.Center;

        [SerializeField, Tooltip("Texture size in pixels. Zero uses the artboard's size.")]
        Vector2Int resolution;

        [SerializeField, Min(0.01f), Tooltip("Multiplies the texture size, for example 2 for high-density displays.")]
        float resolutionScale = 1f;

        [SerializeField, Tooltip("Color the texture is cleared to before drawing. Transparent by default.")]
        Color32 background = new Color32(0, 0, 0, 0);

        [SerializeField, Tooltip("Output premultiplied alpha. Use with a material that blends One / OneMinusSrcAlpha.")]
        bool premultipliedAlpha;

        [SerializeField, Tooltip("Draw on the GPU (a RenderTexture) where it can: Metal so far. Elsewhere, and unless set, the CPU draws (a Texture2D).")]
        bool gpu;

        [SerializeField, Tooltip("Advance with unscaled time, so the artboard keeps playing while Time.timeScale is 0.")]
        bool unscaledTime;

        [SerializeField, Tooltip("Invoked with the name of each event the artboard emits.")]
        UnityEvent<string> onEvent = new UnityEvent<string>();

        [SerializeField, Tooltip("Do not play the sounds of the artboard's events.")]
        bool muted;

        [SerializeField, Tooltip("Open the address of an event that has a url (http and https only), in play mode.")]
        bool openUrls;

        [SerializeField, Tooltip("Plays the sounds of the artboard's events. Left empty, one is added to this object when the first sound plays.")]
        AudioSource audioSource;

        readonly List<string> _events = new List<string>();
        /// <summary>What plays the sounds of events, each with its sound: an event that stops it stops these.</summary>
        readonly List<(uint sound, AudioSource source)> _playing = new List<(uint, AudioSource)>();
        /// <summary>Sounds to play over and over that were not decoded yet when their event came: played when they are.</summary>
        readonly List<(uint sound, float volume, float pitch)> _waiting = new List<(uint, float, float)>();
        readonly List<string> _said = new List<string>();
        ZuriInstance _instance;
        Texture _texture;
        ZuriCompositor _compositor;
        ZuriShaderPaints _shaders;
        // (Its 3D Models drawn on the GPU, with Gpu; and what the compositor reads: theirs and the shader paints'.)
        ZuriModels _models;
        readonly Dictionary<uint, RenderTexture> _drawnOnGpu = new Dictionary<uint, RenderTexture>();

        /// <summary>The asset being played. Setting it restarts playback.</summary>
        public ZuriAsset Asset
        {
            get => asset;
            set
            {
                asset = value;
                Rebuild();
            }
        }

        /// <summary>The playing instance, or null while the player is disabled or has no valid asset.</summary>
        public ZuriInstance Instance => _instance;

        /// <summary>
        /// The texture the artboard is rendered into (8 bits a channel, sRGB, no mipmaps, rows top to
        /// bottom: sample it with a flipped V), or null while nothing is playing: a
        /// <see cref="Texture2D"/> (RGBA32) the CPU renders, or a <see cref="RenderTexture"/> the GPU
        /// draws (with <c>gpu</c> on, where it can).
        /// </summary>
        public Texture Texture => _texture;

        /// <summary>Invoked with the name of each event the artboard emits.</summary>
        public UnityEvent<string> OnEvent => onEvent;

        /// <summary>
        /// While <see cref="OnEvent"/> is being raised: which nested artboard reported that event, as a
        /// path the instance's getters and setters take ("rows/2" is the third copy of the list "rows").
        /// Empty for the artboard's own, and between events.
        /// </summary>
        public string EventSource { get; private set; } = "";

        /// <summary>
        /// Whether the address of an event that has one (an Event with a <c>url</c>) is opened with
        /// <c>Application.OpenURL</c> when it is reported, in play mode: http and https only. Off
        /// unless set.
        /// </summary>
        public bool OpenUrls
        {
            get => openUrls;
            set => openUrls = value;
        }

        /// <summary>
        /// Keeps the sounds of the artboard's events quiet: what plays over and over stops, and comes back
        /// when it is unmuted. An event that names a sound plays it in play mode, as <see cref="AudioSource"/>
        /// would (each on an AudioSource of its own beside it, set as it is), at its pitch and over and over
        /// where it says; an event that stops the sound stops it. Sounds may be uncompressed WAV, FLAC, MP3
        /// or Ogg Vorbis (see <see cref="ZuriAsset.GetSound"/>).
        /// </summary>
        public bool Muted
        {
            get => muted;
            set
            {
                muted = value;
                Hush();
            }
        }

        /// <summary>The sounds the scene has asked to play over and over (until an event stops one), each
        /// with its volume and pitch: what plays while the player is not muted.</summary>
        readonly Dictionary<uint, (float volume, float pitch)> _loops = new Dictionary<uint, (float, float)>();

        // (The Inspector's box sets the field itself.)
        void OnValidate()
        {
            if (Application.isPlaying)
            {
                Hush();
            }
        }

        /// <summary>Whether muting has stopped what the scene plays over and over.</summary>
        bool _hushed;

        /// <summary>Muted, what plays over and over stops; unmuted again, what the scene plays over and over plays again.</summary>
        void Hush()
        {
            if (muted == _hushed)
            {
                return; // (as it was: nothing to stop or start again)
            }
            _hushed = muted;
            StopSounds(null, true);
            if (!muted && _instance != null)
            {
                foreach (var loop in _loops)
                {
                    PlaySound(loop.Key, loop.Value.volume, loop.Value.pitch, true);
                }
            }
        }

        /// <summary>What plays the sounds. Null until one is assigned or the first sound plays.</summary>
        public AudioSource AudioSource
        {
            get => audioSource;
            set => audioSource = value;
        }

        /// <summary>Raised when <see cref="Texture"/> is created, replaced or released.</summary>
        public event Action TextureChanged;

        void OnEnable()
        {
            Rebuild();
        }

        void OnDisable()
        {
            Release();
        }

        void Update()
        {
            if (Application.isPlaying)
            {
                Tick(unscaledTime ? Time.unscaledDeltaTime : Time.deltaTime);
            }
        }

        /// <summary>
        /// Recreates the instance and the texture from the current settings and restarts playback.
        /// Call it after changing serialized settings from code. View-model values are reset.
        /// </summary>
        public void Rebuild()
        {
            Release();
            if (asset == null || !isActiveAndEnabled)
            {
                return;
            }
            try
            {
                ZuriFile file = asset.File;
                _instance = string.IsNullOrEmpty(artboard) ? file.CreateInstance() : file.CreateInstance(artboard);
                if (Application.isPlaying)
                {
                    asset.PrepareSounds();
                }
            }
            catch (Exception e) when (e is ZuriException || e is DllNotFoundException)
            {
                Debug.LogError("Zuri: cannot play '" + asset.name + "': " + e.Message, this);
                return;
            }
            StartPlayback();
            _shaders = new ZuriShaderPaints(asset);

            int width = TargetSize(resolution.x, _instance.Width);
            int height = TargetSize(resolution.y, _instance.Height);
            if (gpu && ZuriCompositor.Supported)
            {
                // (sRGB in a Linear project, as the CPU's texture is marked: the compositor writes
                // the runtime's bytes into it as they are. In a Gamma project nothing is converted.)
                _compositor = new ZuriCompositor();
                if (ZuriModels.Supported)
                {
                    _instance.SetModelsDrawn(SystemInfo.maxTextureSize);
                    _models = new ZuriModels(asset.File);
                }
                var format = QualitySettings.activeColorSpace == ColorSpace.Linear ? GraphicsFormat.R8G8B8A8_SRGB : GraphicsFormat.R8G8B8A8_UNorm;
                var target = new RenderTexture(width, height, 0, format) { name = asset.name, wrapMode = TextureWrapMode.Clamp, hideFlags = HideFlags.HideAndDontSave };
                target.Create();
                _texture = target;
            }
            else
            {
                // Not linear: the runtime writes sRGB-encoded colors.
                _texture = new Texture2D(width, height, TextureFormat.RGBA32, false)
                {
                    name = asset.name,
                    wrapMode = TextureWrapMode.Clamp,
                    hideFlags = HideFlags.HideAndDontSave,
                };
            }
            _instance.Advance(0f);
            Render();
            TextureChanged?.Invoke();
        }

        /// <summary>
        /// Advances the artboard by <paramref name="deltaSeconds"/>, renders if something changed and
        /// dispatches events. The player calls this from Update in play mode; call it yourself to
        /// drive the artboard manually. Returns true if the texture was redrawn.
        /// </summary>
        public bool Tick(float deltaSeconds)
        {
            if (_instance == null)
            {
                return false;
            }
            bool changed = _instance.Advance(deltaSeconds);
            // (A RenderTexture whose contents went, as a device is lost, is drawn again however idle.)
            if (changed || _texture is RenderTexture drawn && !drawn.IsCreated())
            {
                Render();
            }
            // What the scripts said goes to the console, as the web player's does.
            _instance.PollScriptMessages(_said);
            foreach (string message in _said)
            {
                Debug.LogWarning("Zuri: '" + asset.name + "': " + message, this);
            }
            // (A sound over and over asked for while it was decoding plays once it is.)
            for (int i = _waiting.Count - 1; i >= 0 && !muted; i--)
            {
                if (asset.GetSound(_waiting[i].sound) != null)
                {
                    var (sound, volume, pitch) = _waiting[i];
                    _waiting.RemoveAt(i);
                    PlaySound(sound, volume, pitch, true);
                }
            }
            _instance.PollEvents(_events);
            // Sounds and addresses first: a handler below may stop the player. (Of addresses
            // only the web's two schemes: a file is not let open anything else.)
            for (int i = 0; i < _events.Count && Application.isPlaying; i++)
            {
                if (_instance.TryGetEventSound(i, out uint sound, out float volume))
                {
                    _instance.GetEventSoundHow(i, out float pitch, out bool loop, out bool stops);
                    // (What the scene plays over and over is kept, to play again when it is unmuted.)
                    if (stops)
                    {
                        _loops.Remove(sound);
                        StopSounds(sound, false);
                    }
                    else
                    {
                        if (loop)
                        {
                            _loops[sound] = (volume, pitch);
                        }
                        if (!muted)
                        {
                            PlaySound(sound, volume, pitch, loop);
                        }
                    }
                }
                if (openUrls && _instance.TryGetEventUrl(i, out string url) && (url.StartsWith("https://", StringComparison.OrdinalIgnoreCase) || url.StartsWith("http://", StringComparison.OrdinalIgnoreCase)))
                {
                    Application.OpenURL(url);
                }
            }
            if (_events.Count == 0)
            {
                return changed; // (nothing to tell, and nothing made for the collector to clear away)
            }
            // Where each came from is read before any handler runs: one may stop the player,
            // or give it another asset, and the events after it are still told as they were.
            var sources = new string[_events.Count];
            for (int i = 0; i < sources.Length; i++)
            {
                sources[i] = _instance.GetEventSource(i);
            }
            var events = _events.ToArray();
            try
            {
                for (int i = 0; i < events.Length; i++)
                {
                    EventSource = sources[i];
                    onEvent.Invoke(events[i]);
                }
            }
            finally
            {
                EventSource = "";
            }
            return changed;
        }

        /// <summary>
        /// Feeds a pointer event to the artboard. <paramref name="pixel"/> is in <see cref="Texture"/>
        /// pixels with the origin at the top-left of the picture and y pointing down. With several
        /// pointers or buttons, pass each one's <paramref name="pointer"/> and <paramref name="button"/>
        /// (see <see cref="ZuriInstance.Pointer"/>). Returns whether the event was the scene's.
        /// </summary>
        public bool Pointer(ZuriPointerEvent kind, Vector2 pixel, uint pointer = 0, uint button = 0)
        {
            return _instance != null && _instance.Pointer(kind, pixel.x, pixel.y, pointer, button);
        }

        /// <summary>
        /// Scrolls the Layout under <paramref name="pixel"/> by <paramref name="by"/>, both in
        /// <see cref="Texture"/> pixels with y pointing down (see <see cref="ZuriInstance.Wheel"/>).
        /// Returns whether a Layout moved.
        /// </summary>
        public bool Wheel(Vector2 pixel, Vector2 by)
        {
            return _instance != null && _instance.Wheel(pixel.x, pixel.y, by.x, by.y);
        }

        /// <summary>
        /// Tells the artboard that a key went down or up, for its keyDown / keyUp listeners. Returns
        /// true if a listener reacted; the next <see cref="Tick"/> then redraws. <paramref name="key"/>
        /// is named as the web's <c>KeyboardEvent.key</c> names it ("Enter", "Escape", "ArrowLeft",
        /// " " for the space bar, or the character typed): <see cref="KeyName"/> gives the name of a
        /// <see cref="KeyCode"/>. A null key does nothing. Keys are not forwarded automatically.
        /// </summary>
        public bool Key(string key, bool down)
        {
            return _instance != null && key != null && _instance.Key(key, down);
        }

        /// <summary>
        /// A key's press for the TextInput that has the focus, with the keys held (Rive's KeyModifiers: Shift 1,
        /// Ctrl 2, Alt 4, Meta 8; the system's is Meta on Apple's systems, Ctrl elsewhere): true where it took
        /// it. Give a key it did not take to <see cref="Key"/>, as with no TextInput.
        /// </summary>
        public bool EditKey(string key, byte mods)
        {
            byte system = Application.platform == RuntimePlatform.OSXPlayer || Application.platform == RuntimePlatform.OSXEditor || Application.platform == RuntimePlatform.IPhonePlayer ? (byte)8 : (byte)2;
            return _instance != null && key != null && _instance.EditKey(key, mods, system);
        }

        /// <summary>A gamepad came, for the artboard's gamepad listeners (see <see cref="ZuriInstance.GamepadConnected"/>). Gamepads are not forwarded automatically.</summary>
        public void GamepadConnected(int id, bool standard, float[] buttons, float[] axes)
        {
            _instance?.GamepadConnected(id, standard, buttons, axes);
        }

        /// <summary>What changed on a gamepad (see <see cref="ZuriInstance.GamepadUpdate"/>).</summary>
        public bool GamepadUpdate(int id, bool[] axis, uint[] index, float[] value)
        {
            return _instance != null && _instance.GamepadUpdate(id, axis, index, value);
        }

        /// <summary>A gamepad went.</summary>
        public void GamepadDisconnected(int id)
        {
            _instance?.GamepadDisconnected(id);
        }

        /// <summary>Whether a TextInput in the scene has the focus: send it what is typed with <see cref="TypeText"/> (for example from <c>Keyboard.onTextInput</c>), and show a keyboard on the screen.</summary>
        public bool Typing => _instance != null && _instance.Typing();

        /// <summary>Where the caret of the TextInput that has the focus is on <see cref="Texture"/> (see <see cref="ZuriInstance.TryGetCaret"/>).</summary>
        public bool TryGetCaret(out float x, out float y, out float height)
        {
            (x, y, height) = (0f, 0f, 0f);
            return _instance != null && _instance.TryGetCaret(out x, out y, out height);
        }

        /// <summary>Text typed or pasted into the TextInput that has the focus. False where none has it.</summary>
        public bool TypeText(string text)
        {
            return _instance != null && text != null && _instance.TypeText(text);
        }

        /// <summary>What is selected in the TextInput that has the focus, for a copy ("" for none).</summary>
        public string SelectedText()
        {
            return _instance != null ? _instance.SelectedText() : "";
        }

        /// <summary>
        /// Tab (<paramref name="back"/>: Shift-Tab) for the artboard's keyboard focus (objects with a
        /// Focus): true while the focus is in the scene after it, false where it left (move your own
        /// UI's focus on then). Keys are not forwarded automatically, Tab neither.
        /// </summary>
        public bool FocusNext(bool back = false)
        {
            return _instance != null && _instance.FocusNext(back);
        }

        /// <summary>An arrow key: the focus goes to the nearest object that way on the screen (y down). False where none is.</summary>
        public bool FocusToward(float dx, float dy)
        {
            return _instance != null && _instance.FocusToward(dx, dy);
        }

        /// <summary>Gives the focus to the object named <paramref name="name"/>, or with null takes it off everything.</summary>
        public bool Focus(string name)
        {
            return _instance != null && _instance.Focus(name);
        }

        /// <summary>The name of the object that has the keyboard's focus: "" for none.</summary>
        public string Focused()
        {
            return _instance != null ? _instance.Focused() : "";
        }

        /// <summary>
        /// The name <see cref="Key"/> expects for a key that does not type a character, or null for
        /// any other key (for those, pass the character typed).
        /// </summary>
        public static string KeyName(KeyCode code)
        {
            switch (code)
            {
                case KeyCode.Return:
                case KeyCode.KeypadEnter: return "Enter";
                case KeyCode.Escape: return "Escape";
                case KeyCode.Tab: return "Tab";
                case KeyCode.Space: return " ";
                case KeyCode.Backspace: return "Backspace";
                case KeyCode.Delete: return "Delete";
                case KeyCode.LeftArrow: return "ArrowLeft";
                case KeyCode.RightArrow: return "ArrowRight";
                case KeyCode.UpArrow: return "ArrowUp";
                case KeyCode.DownArrow: return "ArrowDown";
                case KeyCode.Home: return "Home";
                case KeyCode.End: return "End";
                case KeyCode.PageUp: return "PageUp";
                case KeyCode.PageDown: return "PageDown";
                default: return null;
            }
        }

        // ---- view-model properties ----
        // Setters return false if nothing is playing or the artboard has no such property.
        // Getters throw in those cases.

        /// <summary>Sets a number property, or an enum to the Option at that position (from 0).</summary>
        public bool SetNumber(string propertyName, float value)
        {
            return _instance != null && _instance.SetNumber(propertyName, value);
        }

        /// <summary>Sets a bool property.</summary>
        public bool SetBool(string propertyName, bool value)
        {
            return _instance != null && _instance.SetBool(propertyName, value);
        }

        /// <summary>Sets a color property.</summary>
        public bool SetColor(string propertyName, Color32 color)
        {
            return _instance != null && _instance.SetColor(propertyName, ToArgb(color));
        }

        /// <summary>Sets a string property, or an enum to the Option with that name.</summary>
        public bool SetString(string propertyName, string value)
        {
            return _instance != null && _instance.SetString(propertyName, value);
        }

        /// <summary>Fires a trigger property.</summary>
        public bool Fire(string propertyName)
        {
            return _instance != null && _instance.Fire(propertyName);
        }

        /// <summary>Reads a number property, or the position of an enum's Option.</summary>
        /// <exception cref="InvalidOperationException">Nothing is playing.</exception>
        /// <exception cref="ZuriException">There is no such property.</exception>
        public float GetNumber(string propertyName)
        {
            return Playing().GetNumber(propertyName);
        }

        /// <summary>Reads a bool property.</summary>
        /// <exception cref="InvalidOperationException">Nothing is playing.</exception>
        /// <exception cref="ZuriException">There is no such property.</exception>
        public bool GetBool(string propertyName)
        {
            return Playing().GetBool(propertyName);
        }

        /// <summary>Reads a color property.</summary>
        /// <exception cref="InvalidOperationException">Nothing is playing.</exception>
        /// <exception cref="ZuriException">There is no such property.</exception>
        public Color32 GetColor(string propertyName)
        {
            uint argb = Playing().GetColor(propertyName);
            return new Color32((byte)(argb >> 16), (byte)(argb >> 8), (byte)argb, (byte)(argb >> 24));
        }

        /// <summary>Reads a string property, or the name of an enum's Option.</summary>
        /// <exception cref="InvalidOperationException">Nothing is playing.</exception>
        /// <exception cref="ZuriException">There is no such property.</exception>
        public string GetString(string propertyName)
        {
            return Playing().GetString(propertyName);
        }

        ZuriInstance Playing()
        {
            return _instance ?? throw new InvalidOperationException("The ZuriPlayer is not playing: it is disabled or has no valid asset.");
        }

        void StartPlayback()
        {
            bool named = !string.IsNullOrEmpty(playbackName);
            bool started = true;
            switch (playback)
            {
                case ZuriPlayback.StateMachine:
                    started = _instance.StateMachines.Count > 0 && _instance.PlayStateMachine(named ? playbackName : _instance.StateMachines[0]);
                    break;
                case ZuriPlayback.Animation:
                    started = _instance.Animations.Count > 0 && _instance.PlayAnimation(named ? playbackName : _instance.Animations[0]);
                    break;
                default:
                    _instance.Autoplay();
                    break;
            }
            if (!started)
            {
                Debug.LogWarning("Zuri: '" + asset.name + "' has no " + (playback == ZuriPlayback.Animation ? "animation" : "state machine") + (named ? " named '" + playbackName + "'" : "") + "; nothing is playing.", this);
            }
        }

        int TargetSize(int pixels, float artboardSize)
        {
            float size = pixels > 0 ? pixels : artboardSize;
            return Mathf.Clamp(Mathf.RoundToInt(size * resolutionScale), 1, MaxSize);
        }

        // Renders straight into the texture's memory: no managed allocation, no copy. Or, on the
        // GPU, the frame recorded and drawn.
        unsafe void Render()
        {
            if (_texture is RenderTexture drawn)
            {
                float a = background.a / 255f;
                var behind = new Color(background.r / 255f * a, background.g / 255f * a, background.b / 255f * a, a);
                if (!drawn.IsCreated())
                {
                    drawn.Create();
                }
                ReadOnlySpan<byte> stream = _instance.RecordInPlace(drawn.width, drawn.height, fit, alignment);
                // (Its shader paints drawn on the GPU, as the frame saw them; one whose texture is
                // made anew the frame has in its own color: recorded again.)
                if (_shaders.Draw(_instance, true))
                {
                    stream = _instance.RecordInPlace(drawn.width, drawn.height, fit, alignment);
                }
                // (Its 3D Models, as the frame has them, into textures of their own: with the paints'.)
                _models?.Draw(_instance);
                _drawnOnGpu.Clear();
                foreach (var each in _models == null ? _shaders.Textures : _shaders.Textures.Concat(_models.Textures))
                {
                    _drawnOnGpu[each.Key] = each.Value;
                }
                if (_compositor.Draw(stream, drawn, behind, !premultipliedAlpha, _drawnOnGpu))
                {
                    return;
                }
                // (A frame the GPU cannot draw as the runtime would, the CPU renders, and it is put on
                // the texture as it is.)
                if (!_unshown)
                {
                    _unshown = true;
                    Debug.LogWarning("Zuri: '" + asset.name + "': a frame the GPU could not draw is drawn by the CPU", this);
                }
                if (_cpuFrame == null || _cpuFrame.width != drawn.width || _cpuFrame.height != drawn.height || _cpuFrame.graphicsFormat != drawn.graphicsFormat)
                {
                    if (_cpuFrame != null)
                    {
                        ZuriAsset.DestroySafely(_cpuFrame);
                    }
                    _cpuFrame = new Texture2D(drawn.width, drawn.height, drawn.graphicsFormat, TextureCreationFlags.None) { hideFlags = HideFlags.HideAndDontSave };
                }
                RenderInto(_cpuFrame);
                Graphics.CopyTexture(_cpuFrame, drawn);
                return;
            }
            RenderInto((Texture2D)_texture);
            // (Its shader paints, as the render saw them, read back: shown from a later render on.)
            _shaders.Draw(_instance, false);
        }

        unsafe void RenderInto(Texture2D texture)
        {
            NativeArray<byte> pixels = texture.GetRawTextureData<byte>();
            var target = new Span<byte>(NativeArrayUnsafeUtility.GetUnsafePtr(pixels), pixels.Length);
            _instance.Render(target, texture.width, texture.height, fit, ToArgb(background), premultipliedAlpha, alignment);
            texture.Apply(false);
        }

        /// <summary>Whether a frame the GPU could not draw has been said (once a file); what the CPU drew it in.</summary>
        bool _unshown;
        Texture2D _cpuFrame;

        void Release()
        {
            // (What this instance plays over and over goes with it.)
            StopSounds(null, true);
            _loops.Clear();
            _hushed = muted;
            _instance?.Dispose();
            _instance = null;
            _compositor?.Dispose();
            _compositor = null;
            _shaders?.Dispose();
            _models?.Dispose();
            _models = null;
            _shaders = null;
            _unshown = false;
            if (_cpuFrame != null)
            {
                ZuriAsset.DestroySafely(_cpuFrame);
                _cpuFrame = null;
            }
            if (_texture != null)
            {
                ZuriAsset.DestroySafely(_texture);
                _texture = null;
                TextureChanged?.Invoke();
            }
        }

        void PlaySound(uint sound, float volume, float pitch, bool loop)
        {
            AudioClip clip = asset.GetSound(sound);
            if (clip == null)
            {
                // (Still decoding: one that plays over and over is kept to play when it is; once, it is let go.)
                if (loop && !_waiting.Exists(of => of.sound == sound))
                {
                    _waiting.Add((sound, volume, pitch));
                }
                return;
            }
            if (audioSource == null)
            {
                audioSource = gameObject.AddComponent<AudioSource>();
                audioSource.playOnAwake = false;
            }
            // Each on an AudioSource of its own beside that one, set as it is (where it is, how loud,
            // where it goes), so that an event can stop it (what has ended is let go of first).
            StopSounds(null, false, true);
            var source = audioSource.gameObject.AddComponent<AudioSource>();
            (source.playOnAwake, source.outputAudioMixerGroup, source.mute, source.priority) = (false, audioSource.outputAudioMixerGroup, audioSource.mute, audioSource.priority);
            (source.spatialBlend, source.panStereo, source.rolloffMode, source.minDistance, source.maxDistance) = (audioSource.spatialBlend, audioSource.panStereo, audioSource.rolloffMode, audioSource.minDistance, audioSource.maxDistance);
            (source.dopplerLevel, source.spread, source.bypassEffects) = (audioSource.dopplerLevel, audioSource.spread, audioSource.bypassEffects);
            (source.spatialize, source.reverbZoneMix, source.ignoreListenerPause, source.ignoreListenerVolume) = (audioSource.spatialize, audioSource.reverbZoneMix, audioSource.ignoreListenerPause, audioSource.ignoreListenerVolume);
            if (audioSource.rolloffMode == AudioRolloffMode.Custom)
            {
                source.SetCustomCurve(AudioSourceCurveType.CustomRolloff, audioSource.GetCustomCurve(AudioSourceCurveType.CustomRolloff));
            }
            // (Set as it is when the sound starts: a later change to it reaches the next sound.)
            (source.clip, source.volume, source.pitch, source.loop) = (clip, volume * audioSource.volume, pitch * audioSource.pitch, loop);
            source.Play();
            _playing.Add((sound, source));
        }

        /// <summary>Stops what plays <paramref name="sound"/> (every sound, where null), or only what plays over and over, or (<paramref name="ended"/>) lets go of what has ended.</summary>
        void StopSounds(uint? sound, bool loopsOnly, bool ended = false)
        {
            if (!ended)
            {
                _waiting.RemoveAll(of => sound == null || of.sound == sound);
            }
            _playing.RemoveAll(of =>
            {
                if (of.source == null)
                {
                    return true;
                }
                if (sound != null && of.sound != sound || loopsOnly && !of.source.loop || ended && of.source.isPlaying)
                {
                    return false;
                }
                of.source.Stop();
                ZuriAsset.DestroySafely(of.source);
                return true;
            });
        }

        static uint ToArgb(Color32 color)
        {
            return (uint)(color.a << 24 | color.r << 16 | color.g << 8 | color.b);
        }
    }
}
