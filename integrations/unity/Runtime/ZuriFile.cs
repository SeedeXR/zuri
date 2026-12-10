using System;
using System.Collections.Generic;
using System.Threading;

namespace Zuri
{
    /// <summary>An error reported by the Zuri runtime. The message is the runtime's own (<c>zuri_last_error</c>).</summary>
    public sealed class ZuriException : Exception
    {
        /// <summary>Creates an exception with the given message.</summary>
        public ZuriException(string message) : base(message)
        {
        }

        /// <summary>
        /// Builds an exception from the calling thread's last native error. Call it right after
        /// the failing native call, on the same thread.
        /// </summary>
        internal static ZuriException FromLastError(string what)
        {
            string detail = ZuriNative.LastError();
            return new ZuriException(detail.Length == 0 ? what : what + ": " + detail);
        }
    }

    /// <summary>
    /// A loaded <c>.zur</c> file: the immutable, shareable description of one or more artboards.
    /// Create <see cref="ZuriInstance"/>s from it to play them. Instances keep their file alive,
    /// so a file may be disposed as soon as its instances exist.
    /// </summary>
    /// <remarks>Use a file from one thread at a time.</remarks>
    public sealed unsafe class ZuriFile : IDisposable
    {
        IntPtr _ptr;
        readonly string[] _artboardNames;

        ZuriFile(IntPtr ptr)
        {
            _ptr = ptr;
            _artboardNames = ZuriNative.ReadNames(ZuriNative.ArtboardName, ptr, ZuriNative.zuri_file_artboard_count(ptr));
        }

        /// <summary>Releases the native file if <see cref="Dispose"/> was not called.</summary>
        ~ZuriFile()
        {
            Free();
        }

        /// <summary>Parses the bytes of a <c>.zur</c> file. The bytes are copied; the caller keeps ownership.</summary>
        /// <exception cref="ZuriException">The bytes are not a valid file, or the native library has a different ABI version.</exception>
        /// <exception cref="DllNotFoundException">The native library is missing for this platform.</exception>
        public static ZuriFile Load(ReadOnlySpan<byte> bytes)
        {
            uint abi = ZuriNative.zuri_abi_version();
            if (abi != ZuriNative.AbiVersion)
            {
                throw new ZuriException("The native zuri library has ABI version " + abi + " but these bindings need version " + ZuriNative.AbiVersion + ". Rebuild the plugin.");
            }
            IntPtr ptr;
            fixed (byte* data = bytes)
            {
                ptr = ZuriNative.zuri_file_load(data, (nuint)bytes.Length);
            }
            if (ptr == IntPtr.Zero)
            {
                throw ZuriException.FromLastError("Could not load the Zuri file");
            }
            return new ZuriFile(ptr);
        }

        /// <summary>Names of the artboards, in file order.</summary>
        public IReadOnlyList<string> ArtboardNames => _artboardNames;

        /// <summary>Number of image assets. The host decodes each one and hands the pixels back with <see cref="SetImage"/>.</summary>
        public int ImageCount
        {
            get
            {
                int count = (int)ZuriNative.zuri_file_image_count(Ptr);
                GC.KeepAlive(this);
                return count;
            }
        }

        /// <summary>
        /// The encoded bytes (PNG, JPEG or WebP) of image asset <paramref name="index"/>.
        /// The memory belongs to the file: do not use the span after the file is disposed, and keep the
        /// file referenced for as long as you read it (a file nothing refers to is freed when collected).
        /// </summary>
        public ReadOnlySpan<byte> GetEncodedImage(int index)
        {
            nuint length;
            byte* bytes = ZuriNative.zuri_file_image_bytes(Ptr, ImageId(index), &length);
            GC.KeepAlive(this);
            return new ReadOnlySpan<byte>(bytes, checked((int)length));
        }

        /// <summary>
        /// A decoded image's pixels (premultiplied RGBA8, a copy), as <see cref="SetImage"/> gave
        /// them; false for one not decoded.
        /// </summary>
        public bool TryGetImagePixels(uint id, out byte[] pixels, out int width, out int height)
        {
            uint w, h;
            byte* at = ZuriNative.zuri_file_image_pixels(Ptr, id, &w, &h);
            pixels = at != null ? new ReadOnlySpan<byte>(at, checked((int)(w * h * 4))).ToArray() : null;
            GC.KeepAlive(this);
            (width, height) = ((int)w, (int)h);
            return at != null;
        }

        /// <summary>Number of shader assets: the shaders of the file's shader paints (the importer makes a Unity shader of each).</summary>
        public int ShaderCount
        {
            get
            {
                int count = (int)ZuriNative.zuri_file_shader_count(Ptr);
                GC.KeepAlive(this);
                return count;
            }
        }

        /// <summary>The id of shader asset <paramref name="index"/>: a <see cref="ZuriShaderRequest.Asset"/>.</summary>
        /// <exception cref="ArgumentOutOfRangeException">There is no shader asset at this index.</exception>
        public uint ShaderId(int index)
        {
            uint id = ZuriNative.zuri_file_shader_id(Ptr, unchecked((uint)index));
            GC.KeepAlive(this);
            return id != ZuriNative.None ? id : throw new ArgumentOutOfRangeException(nameof(index), index, "The file has no shader asset at this index.");
        }

        /// <summary>
        /// The HLSL of the shader asset with this id (from <see cref="ShaderId"/>), as <c>zuri build</c>
        /// translated it: a fragment entry <c>zuri_fragment</c>, its values a loose
        /// <c>float4 zuri_values[2]</c> (width, height, time, 0; the paint's p0..p3). Empty for none,
        /// or for a file built before that form (2026-12-09), which has them in a constant buffer.
        /// </summary>
        public string GetShaderHlsl(uint id)
        {
            string hlsl = ZuriNative.ReadName(ZuriNative.ShaderHlsl, Ptr, id);
            GC.KeepAlive(this);
            return hlsl.Contains("\nfloat4 zuri_values[2];\n") ? hlsl : "";
        }

        /// <summary>Number of audio assets: the sounds that events of this file play. The host decodes and plays them.</summary>
        public int SoundCount
        {
            get
            {
                int count = (int)ZuriNative.zuri_file_sound_count(Ptr);
                GC.KeepAlive(this);
                return count;
            }
        }

        /// <summary>
        /// The id of audio asset <paramref name="index"/>, which is what
        /// <see cref="ZuriInstance.TryGetEventSound"/> reports for an event that plays it.
        /// </summary>
        /// <exception cref="ArgumentOutOfRangeException">The file has no audio asset at this index.</exception>
        public uint SoundId(int index)
        {
            // A negative index wraps to one the runtime rejects.
            uint id = ZuriNative.zuri_file_sound_id(Ptr, unchecked((uint)index));
            GC.KeepAlive(this);
            if (id == ZuriNative.None)
            {
                throw new ArgumentOutOfRangeException(nameof(index), index, "The file has no audio asset at this index.");
            }
            return id;
        }

        /// <summary>
        /// The encoded bytes (WAV, MP3, OGG...) of the audio asset with this id (from <see cref="SoundId"/>
        /// or <see cref="ZuriInstance.TryGetEventSound"/>); empty if the file has no such sound.
        /// The memory belongs to the file: do not use the span after the file is disposed, and keep the
        /// file referenced for as long as you read it (a file nothing refers to is freed when collected).
        /// </summary>
        public ReadOnlySpan<byte> GetEncodedSound(uint id)
        {
            nuint length;
            byte* bytes = ZuriNative.zuri_file_sound_bytes(Ptr, id, &length);
            GC.KeepAlive(this);
            return new ReadOnlySpan<byte>(bytes, checked((int)length));
        }

        /// <summary>
        /// Decodes sound <paramref name="id"/> where it is a FLAC (Unity decodes none): its samples,
        /// the channels of each frame one after another, from -1 to 1. False for any other sound.
        /// </summary>
        public bool TryDecodeFlac(uint id, out float[] samples, out int channels, out int sampleRate)
        {
            (samples, channels, sampleRate) = (null, 0, 0);
            // (Only a FLAC asks the library, which a build without its `flac` feature (a phone's, WebGL's) lacks.)
            ReadOnlySpan<byte> encoded = GetEncodedSound(id);
            if (encoded.Length < 4 || encoded[0] != 'f' || encoded[1] != 'L' || encoded[2] != 'a' || encoded[3] != 'C')
            {
                return false;
            }
            uint rate, count;
            nuint n = ZuriNative.zuri_file_sound_flac(Ptr, id, null, 0, &rate, &count);
            // (No more than its header could hold of samples: FLAC packs silence to about a
            // four-thousandth, no tighter, so a header claiming more is not believed.)
            if (n == 0 || count == 0 || n > int.MaxValue || n > (nuint)encoded.Length * 4096)
            {
                return false;
            }
            samples = new float[(int)n];
            nuint decoded;
            fixed (float* to = samples)
            {
                decoded = ZuriNative.zuri_file_sound_flac(Ptr, id, to, n, null, null);
            }
            GC.KeepAlive(this);
            (channels, sampleRate) = ((int)count, (int)rate);
            // (One that does not decode to what its header says plays as none, said.)
            return decoded == n;
        }

        /// <summary>
        /// Supplies the decoded pixels of image asset <paramref name="index"/>: straight-alpha RGBA8,
        /// rows top to bottom, exactly <c>width * height * 4</c> bytes. Affects every instance of this file.
        /// </summary>
        /// <exception cref="ArgumentException">The span is not <c>width * height * 4</c> bytes long.</exception>
        /// <exception cref="ZuriException">The runtime rejected the image.</exception>
        public void SetImage(int index, int width, int height, ReadOnlySpan<byte> rgba)
        {
            if (width <= 0 || height <= 0 || rgba.Length != (long)width * height * 4)
            {
                throw new ArgumentException("Image pixels must be exactly width * height * 4 bytes.", nameof(rgba));
            }
            bool ok;
            fixed (byte* pixels = rgba)
            {
                ok = ZuriNative.zuri_file_set_image(Ptr, ImageId(index), (uint)width, (uint)height, pixels);
            }
            GC.KeepAlive(this);
            if (!ok)
            {
                throw ZuriException.FromLastError("Could not set image " + index);
            }
        }

        /// <summary>
        /// Which of this file's scripts may run: none, those from source (the default), or only
        /// those signed (<c>zuri sign</c>) by a key given to <see cref="TrustScriptKey"/>. For the
        /// instances made after, and the scripts not yet run in those made before.
        /// </summary>
        public void SetScripts(ZuriScripts scripts)
        {
            ZuriNative.zuri_file_set_scripts(Ptr, (uint)scripts);
            GC.KeepAlive(this);
        }

        /// <summary>
        /// A public key whose signed scripts may run: the 64 hex digits <c>zuri keygen</c> prints.
        /// </summary>
        /// <exception cref="ArgumentException">The key is not 64 hex digits.</exception>
        public void TrustScriptKey(string hex)
        {
            if (hex == null || hex.Length != 64)
            {
                throw new ArgumentException("A script key is 64 hex digits.", nameof(hex));
            }
            var key = new byte[32];
            for (int i = 0; i < 32; i++)
            {
                if (!byte.TryParse(hex.AsSpan(i * 2, 2), System.Globalization.NumberStyles.HexNumber, null, out key[i]))
                {
                    throw new ArgumentException("A script key is 64 hex digits.", nameof(hex));
                }
            }
            fixed (byte* bytes = key)
            {
                ZuriNative.zuri_file_trust_script_key(Ptr, bytes);
            }
            GC.KeepAlive(this);
        }

        /// <summary>
        /// How long one call of a script may run (<paramref name="callMs"/>, 200 unless said), how
        /// long an instance's scripts may run in all in one frame (<paramref name="frameMs"/>, 0 for
        /// no such limit), and how many megabytes all this file's instances' scripts may hold
        /// (<paramref name="memoryMb"/>, 64).
        /// </summary>
        /// <exception cref="ArgumentException">A call limit or a memory of 0 or less, or a frame below 0.</exception>
        public void SetScriptLimits(int callMs, int frameMs, int memoryMb)
        {
            if (callMs <= 0 || frameMs < 0 || memoryMb <= 0)
            {
                throw new ArgumentException("A call limit and a memory are more than 0, and a frame's time 0 or more.");
            }
            ZuriNative.zuri_file_set_script_limits(Ptr, (uint)callMs, (uint)frameMs, (uint)memoryMb);
            GC.KeepAlive(this);
        }

        /// <summary>Creates a playable instance of the artboard at <paramref name="artboard"/>.</summary>
        /// <exception cref="ZuriException">There is no such artboard.</exception>
        public ZuriInstance CreateInstance(int artboard = 0)
        {
            // A negative index wraps to one the runtime rejects.
            IntPtr instance = ZuriNative.zuri_instance_new(Ptr, unchecked((uint)artboard));
            GC.KeepAlive(this);
            if (instance == IntPtr.Zero)
            {
                throw ZuriException.FromLastError("Could not create an instance of artboard " + artboard);
            }
            return new ZuriInstance(instance);
        }

        /// <summary>Creates a playable instance of the artboard called <paramref name="artboardName"/>.</summary>
        /// <exception cref="ZuriException">There is no artboard with that name.</exception>
        public ZuriInstance CreateInstance(string artboardName)
        {
            int index = Array.IndexOf(_artboardNames, artboardName);
            if (index < 0)
            {
                throw new ZuriException("The file has no artboard named '" + artboardName + "'.");
            }
            return CreateInstance(index);
        }

        /// <summary>Releases the native file. Instances created from it stay valid.</summary>
        public void Dispose()
        {
            Free();
            GC.SuppressFinalize(this);
        }

        IntPtr Ptr => _ptr != IntPtr.Zero ? _ptr : throw new ObjectDisposedException(nameof(ZuriFile));

        uint ImageId(int index)
        {
            // A negative index wraps to one the runtime rejects.
            uint id = ZuriNative.zuri_file_image_id(Ptr, unchecked((uint)index));
            if (id == ZuriNative.None)
            {
                throw new ArgumentOutOfRangeException(nameof(index), index, "The file has no image asset at this index.");
            }
            return id;
        }

        void Free()
        {
            IntPtr ptr = Interlocked.Exchange(ref _ptr, IntPtr.Zero);
            if (ptr != IntPtr.Zero)
            {
                ZuriNative.zuri_file_free(ptr);
            }
        }
    }
}
