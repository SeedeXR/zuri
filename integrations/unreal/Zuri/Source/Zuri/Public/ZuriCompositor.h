#pragma once

#include "CoreMinimal.h"

class UTextureRenderTarget2D;

namespace Zuri
{
	/**
	 * Draws a frame recorded as a stream (UZuriInstance::Record) into Target on the GPU, with the
	 * runtime's own shader (Shaders/Private/ZuriCompositor.usf, generated from the WGSL every host
	 * draws with): the CPU's Render within 3 levels, premultiplied, its bytes as they are (a target
	 * of 8 bits a channel, linear, one sample: its first row the frame's top). Over Background,
	 * premultiplied. False, and nothing drawn, where it cannot: a GPU below SM5, a target of another
	 * kind or not made, a stream of another size than Target's, not whole, or past what the GPU holds.
	 */
	ZURI_API bool DrawStream(TArray<uint8> Stream, UTextureRenderTarget2D* Target, FLinearColor Background = FLinearColor::Transparent);
}
