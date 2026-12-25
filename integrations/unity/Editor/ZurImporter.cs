using System;
using System.IO;
using UnityEditor;
using UnityEditor.AssetImporters;
using UnityEngine;

namespace Zuri.Editor
{
    /// <summary>
    /// Imports <c>.zur</c> files as <see cref="ZuriAsset"/>s, with the first frame of the first
    /// artboard as the asset's thumbnail, and a shader made of each shader asset's HLSL (Unity
    /// compiles none at run time), which the player draws its shader paints with.
    /// </summary>
    [ScriptedImporter(4, "zur")]
    public sealed class ZurImporter : ScriptedImporter
    {
        const int ThumbnailSize = 128;

        // (Here and not on the asset, which every import makes anew.)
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

        /// <inheritdoc/>
        public override void OnImportAsset(AssetImportContext ctx)
        {
            try
            {
                ZuriAsset asset = ZuriAsset.Create(File.ReadAllBytes(ctx.assetPath));
                asset.scripts = scripts;
                asset.trustedScriptKeys = trustedScriptKeys;
                asset.scriptCallMs = scriptCallMs;
                asset.scriptFrameMs = scriptFrameMs;
                asset.scriptMemoryMb = scriptMemoryMb;
                Texture2D thumbnail = asset.Artboards.Count > 0 ? asset.RenderPreview(ThumbnailSize, ThumbnailSize) : null;
                ctx.AddObjectToAsset("asset", asset, thumbnail);
                ctx.SetMainObject(asset);
                var shaders = new Shader[asset.File.ShaderCount];
                for (int i = 0; i < shaders.Length; i++)
                {
                    uint id = asset.File.ShaderId(i);
                    string hlsl = asset.File.GetShaderHlsl(id);
                    if (hlsl.Length == 0)
                    {
                        ctx.LogImportWarning("Zuri: shader asset " + id + " of '" + ctx.assetPath + "' has no HLSL Unity takes (a file built before 2026-12-09?): build it again with zuri build. Its paints show their own color.");
                        continue;
                    }
                    // (Named by the asset's GUID: a path may hold a quote. Compiled for the editor's
                    // graphics API, so that its errors are seen here.)
                    Shader shader = ShaderUtil.CreateShaderAsset(ctx, ZuriShaderPaints.ShaderLab(hlsl, "Hidden/Zuri/Paint/" + AssetDatabase.AssetPathToGUID(ctx.assetPath) + "/" + id), true);
                    foreach (ShaderMessage message in ShaderUtil.GetShaderMessages(shader))
                    {
                        if (message.severity == UnityEditor.Rendering.ShaderCompilerMessageSeverity.Error)
                        {
                            ctx.LogImportWarning("Zuri: shader asset " + id + " of '" + ctx.assetPath + "' does not compile for " + message.platform + ": " + message.message + " (line " + message.line + "). Its paints show their own color.");
                        }
                    }
                    ctx.AddObjectToAsset("shader " + id, shader);
                    shaders[i] = ShaderUtil.ShaderHasError(shader) ? null : shader;
                }
                asset.shaders = shaders;
                for (int i = 0; i < asset.File.SoundCount; i++)
                {
                    ReadOnlySpan<byte> sound = asset.File.GetEncodedSound(asset.File.SoundId(i));
                    if (!ZuriWav.TryDecode(sound, out _, out _, out _) && ZuriWav.Compressed(sound) == null)
                    {
                        ctx.LogImportWarning("Zuri: sound " + i + " of '" + ctx.assetPath + "' is none Unity decodes at run time (uncompressed WAV, MP3, Ogg Vorbis), and will not be played.");
                    }
                }
            }
            catch (Exception e) when (e is ZuriException || e is DllNotFoundException || e is EntryPointNotFoundException)
            {
                // DllNotFoundException: the native plugin has not been built for this editor platform;
                // EntryPointNotFoundException: it is older than the package (build it again).
                ctx.LogImportError("Zuri: cannot import '" + ctx.assetPath + "': " + e.Message);
            }
        }
    }
}
