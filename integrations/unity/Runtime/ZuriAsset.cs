using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using UnityEngine;
using UnityEngine.Networking;

// (The importer gives an asset the shaders it made of the file's.)
[assembly: System.Runtime.CompilerServices.InternalsVisibleTo("Zuri.Editor")]

namespace Zuri
{
    /// <summary>What a <see cref="ZuriAsset"/> knows about one artboard without loading it.</summary>
    [Serializable]
    public struct ZuriArtboardInfo
    {
        /// <summary>The artboard's name.</summary>
        public string Name;

        /// <summary>Width in artboard units.</summary>
        public float Width;

        /// <summary>Height in artboard units.</summary>
        public float Height;

        /// <summary>Names of the artboard's animations.</summary>
        public string[] Animations;

        /// <summary>Names of the artboard's state machines.</summary>
        public string[] StateMachines;

        /// <summary>The artboard's view-model properties.</summary>
        public ZuriProperty[] Properties;
    }

    /// <summary>
    /// A <c>.zur</c> file as a Unity asset: the raw bytes plus a description of its artboards.
    /// Dropping a <c>.zur</c> into the project creates one; <see cref="Create"/> makes one at
    /// runtime, for example from downloaded bytes.
    /// </summary>
    [Icon(ZuriAsset.Icon)]
    public sealed class ZuriAsset : ScriptableObject
    {
        /// <summary>The Zuri logo (brand/zuri-logo-128.png), which the editor shows for Zuri's components and for an asset without a picture of its own.</summary>
        internal const string Icon = "Packages/com.seedexr.zuri/Editor/Icons/Zuri.png";

        [SerializeField, HideInInspector] byte[] bytes = Array.Empty<byte>();
        [SerializeField] ZuriArtboardInfo[] artboards = Array.Empty<ZuriArtboardInfo>();
        // The importer's shader of each shader asset, in the file's order (ZuriFile.ShaderId): null where none was made.
        [SerializeField, HideInInspector] internal Shader[] shaders = Array.Empty<Shader>();

        [SerializeField, Tooltip("Which of the file's scripts run: none, those from source, or only those signed by a trusted key.")]
        ZuriScripts scripts = ZuriScripts.Source;

        [SerializeField, Tooltip("Public keys (64 hex digits each, as zuri keygen prints them) whose signed scripts run.")]
        string[] trustedScriptKeys = Array.Empty<string>();

        [SerializeField, Min(1), Tooltip("How long one call of a script may run, in milliseconds.")]
        int scriptCallMs = 200;

        [SerializeField, Min(0), Tooltip("How long an instance's scripts may run in all in one frame, in milliseconds; 0 for no such limit.")]
        int scriptFrameMs;

        [SerializeField, Min(1), Tooltip("How many megabytes all the file's instances' scripts may hold.")]
        int scriptMemoryMb = 64;

        ZuriFile _file;
        byte[] _fileBytes;
        // The file's sounds as clips, by audio asset id: null for one that cannot be decoded.
        readonly Dictionary<uint, AudioClip> _sounds = new Dictionary<uint, AudioClip>();
        readonly Dictionary<uint, UnityWebRequest> _loading = new Dictionary<uint, UnityWebRequest>();

        /// <summary>The file's artboards, in file order.</summary>
        public IReadOnlyList<ZuriArtboardInfo> Artboards => artboards;

        /// <summary>
        /// The loaded file, shared by every player of this asset, with its image assets decoded.
        /// Owned by the asset: do not dispose it.
        /// </summary>
        /// <exception cref="ZuriException">The bytes are not a valid <c>.zur</c> file.</exception>
        public ZuriFile File
        {
            get
            {
                // A reimport deserializes a new array into `bytes`; that invalidates the cache.
                if (_file == null || !ReferenceEquals(_fileBytes, bytes))
                {
                    ReleaseFile();
                    ZuriFile file = ZuriFile.Load(bytes);
                    try
                    {
                        file.SetScripts(scripts);
                        // (Clamped, as the inspector does: an asset changed by hand still loads.)
                        file.SetScriptLimits(Math.Max(scriptCallMs, 1), Math.Max(scriptFrameMs, 0), Math.Max(scriptMemoryMb, 1));
                        foreach (string key in trustedScriptKeys)
                        {
                            // (A key pasted with a space round it is that key; an empty row is
                            // none; one that is no key is said, and the file plays on.)
                            string hex = key?.Trim() ?? "";
                            if (hex.Length == 0)
                            {
                                continue;
                            }
                            try
                            {
                                file.TrustScriptKey(hex);
                            }
                            catch (ArgumentException)
                            {
                                Debug.LogWarning("Zuri: '" + name + "': a trusted script key is 64 hex digits, not '" + hex + "'.", this);
                            }
                        }
                        DecodeImages(file);
                    }
                    catch
                    {
                        // Not cached: a file missing some of its images would be handed out silently.
                        file.Dispose();
                        throw;
                    }
                    _file = file;
                    _fileBytes = bytes;
                }
                return _file;
            }
        }

        /// <summary>Creates an asset from the bytes of a <c>.zur</c> file. The array is kept, not copied.</summary>
        /// <exception cref="ZuriException">The bytes are not a valid <c>.zur</c> file.</exception>
        public static ZuriAsset Create(byte[] zurBytes)
        {
            ZuriArtboardInfo[] infos;
            using (ZuriFile file = ZuriFile.Load(zurBytes))
            {
                infos = new ZuriArtboardInfo[file.ArtboardNames.Count];
                for (int i = 0; i < infos.Length; i++)
                {
                    using (ZuriInstance instance = file.CreateInstance(i))
                    {
                        infos[i] = new ZuriArtboardInfo
                        {
                            Name = file.ArtboardNames[i],
                            Width = instance.Width,
                            Height = instance.Height,
                            Animations = instance.Animations.ToArray(),
                            StateMachines = instance.StateMachines.ToArray(),
                            Properties = instance.Properties.ToArray(),
                        };
                    }
                }
            }
            ZuriAsset asset = CreateInstance<ZuriAsset>();
            asset.bytes = zurBytes;
            asset.artboards = infos;
            return asset;
        }

        /// <summary>
        /// Renders the first frame of the first artboard into a new, upright texture
        /// (unlike <see cref="ZuriPlayer.Texture"/>, row 0 is the bottom row). The caller owns the texture.
        /// </summary>
        public Texture2D RenderPreview(int width, int height)
        {
            var pixels = new Color32[width * height];
            using (ZuriInstance instance = File.CreateInstance())
            {
                instance.Autoplay();
                instance.Advance(0f);
                instance.Render(MemoryMarshal.AsBytes(pixels.AsSpan()), width, height);
            }
            FlipRows(pixels, width, height);
            var texture = new Texture2D(width, height, TextureFormat.RGBA32, false);
            texture.SetPixels32(pixels);
            texture.Apply();
            return texture;
        }

        /// <summary>
        /// The clip for the audio asset with this id (what <see cref="ZuriInstance.TryGetEventSound"/>
        /// reports), decoded on first use and shared by every player of this asset. An
        /// uncompressed WAV is decoded at once, and a FLAC (by Zuri's library); an MP3 or an Ogg
        /// Vorbis in the background, by Unity (null until it is ready: <see cref="PrepareSounds"/>
        /// starts them early). Null for a sound neither decodes at run time (a compressed WAV).
        /// </summary>
        public AudioClip GetSound(uint id)
        {
            ZuriFile file = File;
            if (_sounds.TryGetValue(id, out AudioClip clip) || _loading.ContainsKey(id))
            {
                return clip;
            }
            ReadOnlySpan<byte> encoded = file.GetEncodedSound(id);
            string compressed = ZuriWav.Compressed(encoded);
            if (ZuriWav.TryDecode(encoded, out float[] samples, out int channels, out int sampleRate) || file.TryDecodeFlac(id, out samples, out channels, out sampleRate))
            {
                clip = AudioClip.Create(name + " sound " + id, samples.Length / channels, channels, sampleRate, false);
                clip.hideFlags = HideFlags.HideAndDontSave;
                clip.SetData(samples, 0);
            }
            else if (compressed != null && Application.platform != RuntimePlatform.WebGLPlayer)
            {
                if (Load(id, encoded.ToArray(), compressed))
                {
                    return null;
                }
            }
            else
            {
                Debug.LogWarning("Zuri: sound " + id + " of '" + name + "' is none Unity decodes at run time here (uncompressed WAV and FLAC; MP3 and Ogg Vorbis but on WebGL), and will not be played.", this);
            }
            _sounds[id] = clip;
            return clip;
        }

        /// <summary>
        /// Starts decoding each of the file's sounds that Unity decodes in the background (an MP3,
        /// an Ogg Vorbis), so that it is ready by the time an event plays it. A player does this as
        /// it starts in play mode.
        /// </summary>
        public void PrepareSounds()
        {
            ZuriFile file = File;
            // (On WebGL Unity decodes none from a file: each is said when it is due.)
            for (int i = 0; i < file.SoundCount && Application.platform != RuntimePlatform.WebGLPlayer; i++)
            {
                // (A WAV is decoded at once when it is first played: not here, all of them.)
                if (ZuriWav.Compressed(file.GetEncodedSound(file.SoundId(i))) != null)
                {
                    GetSound(file.SoundId(i));
                }
            }
        }

        // Unity decodes a compressed sound only from a URL: through a file of the cache, named by
        // what it holds, so that a sound is written once and kept for the next time (none piles
        // up). False, and said, where that file cannot be written.
        // ponytail: not on WebGL, which has no file:// to read; the browser's decoder would be the way there.
        bool Load(uint id, byte[] encoded, string kind)
        {
            UnityWebRequest request;
            try
            {
                string path = ZuriWav.CacheFile(Application.temporaryCachePath, "zuri-" + Hash128.Compute(encoded) + "." + kind)
                    ?? throw new System.IO.IOException("the cache folder is not a full path");
                if (!System.IO.File.Exists(path) || new System.IO.FileInfo(path).Length != encoded.Length)
                {
                    System.IO.File.WriteAllBytes(path, encoded);
                }
                request = UnityWebRequestMultimedia.GetAudioClip(ZuriWav.FileUrl(path), kind == "ogg" ? AudioType.OGGVORBIS : AudioType.MPEG);
            }
            catch (Exception e)
            {
                // (Whatever it is (a full disk, a cache path of none), a player still starts without the sound.)
                Debug.LogWarning("Zuri: sound " + id + " of '" + name + "' could not be written for Unity to decode (" + e.Message + "), and will not be played.", this);
                return false;
            }
            _loading[id] = request;
            request.SendWebRequest().completed += _ =>
            {
                try
                {
                    // (Let go of meanwhile: the file was released, and this is no longer its.)
                    if (!_loading.TryGetValue(id, out UnityWebRequest current) || current != request)
                    {
                        return;
                    }
                    _loading.Remove(id);
                    AudioClip clip = request.result == UnityWebRequest.Result.Success ? DownloadHandlerAudioClip.GetContent(request) : null;
                    if (clip != null)
                    {
                        clip.name = name + " sound " + id;
                        clip.hideFlags = HideFlags.HideAndDontSave;
                    }
                    else
                    {
                        Debug.LogWarning("Zuri: sound " + id + " of '" + name + "' could not be decoded (" + request.error + "), and will not be played.", this);
                    }
                    _sounds[id] = clip;
                }
                finally
                {
                    request.Dispose();
                }
            };
            return true;
        }

        void OnDisable()
        {
            ReleaseFile();
        }

        // What scripts may run was changed in the inspector: the next player loads the file
        // again with it (one already playing keeps what it was made with).
        void OnValidate()
        {
            ReleaseFile();
        }

        void ReleaseFile()
        {
            _file?.Dispose();
            _file = null;
            var loading = _loading.Values.ToList();
            _loading.Clear();
            loading.ForEach(request => request.Abort());
            foreach (AudioClip clip in _sounds.Values)
            {
                if (clip != null)
                {
                    DestroySafely(clip);
                }
            }
            _sounds.Clear();
        }

        /// <summary>The shader the importer made of shader asset <paramref name="id"/>, or null: none, or one this GPU does not run.</summary>
        internal Shader ShaderOf(uint id)
        {
            ZuriFile file = File;
            for (int i = 0; i < shaders.Length && i < file.ShaderCount; i++)
            {
                if (file.ShaderId(i) == id)
                {
                    return shaders[i] != null && shaders[i].isSupported ? shaders[i] : null;
                }
            }
            return null;
        }

        /// <summary>Destroys a Unity object the right way for play mode and edit mode.</summary>
        internal static void DestroySafely(UnityEngine.Object target)
        {
            if (Application.isPlaying)
            {
                Destroy(target);
            }
            else
            {
                DestroyImmediate(target);
            }
        }

        // The runtime does not decode images: the host does, and hands the pixels back.
        static void DecodeImages(ZuriFile file)
        {
            int count = file.ImageCount;
            if (count == 0)
            {
                return;
            }
            var texture = new Texture2D(2, 2, TextureFormat.RGBA32, false);
            try
            {
                for (int i = 0; i < count; i++)
                {
                    if (!texture.LoadImage(file.GetEncodedImage(i).ToArray()))
                    {
                        Debug.LogWarning("Zuri: image asset " + i + " could not be decoded (Unity reads PNG and JPEG) and will not be drawn.");
                        continue;
                    }
                    // Unity's rows run bottom to top, Zuri's top to bottom.
                    Color32[] pixels = texture.GetPixels32();
                    FlipRows(pixels, texture.width, texture.height);
                    file.SetImage(i, texture.width, texture.height, MemoryMarshal.AsBytes(pixels.AsSpan()));
                }
            }
            finally
            {
                DestroySafely(texture);
            }
        }

        static void FlipRows(Color32[] pixels, int width, int height)
        {
            for (int top = 0, bottom = height - 1; top < bottom; top++, bottom--)
            {
                for (int x = 0; x < width; x++)
                {
                    Color32 swap = pixels[top * width + x];
                    pixels[top * width + x] = pixels[bottom * width + x];
                    pixels[bottom * width + x] = swap;
                }
            }
        }
    }
}
