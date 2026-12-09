#pragma once

#include "CoreMinimal.h"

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
	 */
	ZURI_API bool DrawStream(TArray<uint8> Stream, UTextureRenderTarget2D* Target, FLinearColor Background = FLinearColor::Transparent, bool bStraight = false);
}
