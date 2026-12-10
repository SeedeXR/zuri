#pragma once

#include "CoreMinimal.h"
#include "UObject/ObjectPtr.h"

class UMaterialInstanceDynamic;
class UTexture2D;
class UTextureRenderTarget2D;

namespace Zuri
{
	/**
	 * Draws a frame recorded as a stream (UZuriInstance::Record) into Target on the GPU, with the
	 * runtime's own shader (Shaders/Private/ZuriCompositor.usf, generated from the WGSL every host
	 * draws with): the CPU's Render within 3 levels where premultiplied, its bytes as they are in a
	 * target of 8 bits a channel, one sample (linear, or sRGB, which then holds the same bytes), its
	 * first row the frame's top; with bStraight, straight alpha. Over Background, premultiplied.
	 * False, and nothing drawn, where it cannot: a GPU below SM5, a target of another kind or not
	 * made, a stream of another size than Target's, not whole, or past what the GPU holds.
	 * Shaders: the texture of each shader paint the stream has drawn on the GPU
	 * (UZuriInstance draws them: SetDrawOnGpu), by its ShaderPaint, premultiplied, of the size its
	 * request asked; a stream with one not there is refused.
	 */
	ZURI_API bool DrawStream(TArray<uint8> Stream, UTextureRenderTarget2D* Target, FLinearColor Background = FLinearColor::Transparent, bool bStraight = false, const TMap<uint32, TObjectPtr<UTextureRenderTarget2D>>& Shaders = TMap<uint32, TObjectPtr<UTextureRenderTarget2D>>());

	/**
	 * Draws a shader paint's material (made by the importer of its HLSL: UZuriFile::ShaderMaterials,
	 * its ZuriView and ZuriParams set) into Out, of Out's size: its color into Color and its alpha
	 * into Alpha (each of that size), put together straight or premultiplied (for DrawStream).
	 */
	ZURI_API void DrawShaderPaint(UMaterialInstanceDynamic* Material, UTextureRenderTarget2D* Color, UTextureRenderTarget2D* Alpha, UTextureRenderTarget2D* Out, bool bPremultiply);

	/**
	 * Draws a 3D Model the runtime asked to be drawn on the GPU (zuri_instance_model_request): its
	 * corners (12 floats each) into Out, premultiplied, with a depth buffer of its own, painted with
	 * Picture (its pixels as the runtime has them), or its lit colors where none.
	 */
	ZURI_API void DrawModel(TArray<float> Corners, UTexture2D* Picture, UTextureRenderTarget2D* Out);
}
