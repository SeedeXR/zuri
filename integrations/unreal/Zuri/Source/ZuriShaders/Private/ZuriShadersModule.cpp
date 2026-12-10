#include "Interfaces/IPluginManager.h"
#include "Misc/Paths.h"
#include "Modules/ModuleManager.h"
#include "ShaderCore.h"
#include "ZuriShaders.h"

IMPLEMENT_GLOBAL_SHADER(FZuriCompositorVS, "/Plugin/Zuri/Private/ZuriCompositor.usf", "vs", SF_Vertex);
IMPLEMENT_GLOBAL_SHADER(FZuriCompositorPS, "/Plugin/Zuri/Private/ZuriCompositor.usf", "fs", SF_Pixel);
IMPLEMENT_GLOBAL_SHADER(FZuriPresentPS, "/Plugin/Zuri/Private/ZuriPresent.usf", "MainPS", SF_Pixel);
IMPLEMENT_GLOBAL_SHADER(FZuriPaintPS, "/Plugin/Zuri/Private/ZuriPaint.usf", "MainPS", SF_Pixel);
IMPLEMENT_GLOBAL_SHADER(FZuriModelVS, "/Plugin/Zuri/Private/ZuriModel.usf", "vs", SF_Vertex);
IMPLEMENT_GLOBAL_SHADER(FZuriModelPS, "/Plugin/Zuri/Private/ZuriModel.usf", "fs", SF_Pixel);

class FZuriShadersModule : public IModuleInterface
{
public:
	virtual void StartupModule() override
	{
		// The plugin's Shaders folder, as /Plugin/Zuri: what the shaders above are found in.
		const FString Shaders = FPaths::Combine(IPluginManager::Get().FindPlugin(TEXT("Zuri"))->GetBaseDir(), TEXT("Shaders"));
		AddShaderSourceDirectoryMapping(TEXT("/Plugin/Zuri"), Shaders);
	}
};

IMPLEMENT_MODULE(FZuriShadersModule, ZuriShaders)
