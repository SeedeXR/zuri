#include "ZuriFileFactory.h"

#include "EditorFramework/AssetImportData.h"
#include "Factories/SoundFactory.h"
#include "MaterialShared.h"
#include "Materials/Material.h"
#include "Materials/MaterialExpressionCustom.h"
#include "Materials/MaterialExpressionScalarParameter.h"
#include "Materials/MaterialExpressionTextureCoordinate.h"
#include "Materials/MaterialExpressionVectorParameter.h"
#include "RHIGlobals.h"
#include "Misc/FeedbackContext.h"
#include "Misc/FileHelper.h"
#include "Sound/SoundWave.h"
#include "UObject/Package.h"
#include "UObject/UObjectHash.h"
#include "ZuriFile.h"

/**
 * Makes a Sound Wave of each sound in the file, with the engine's own importer, and keeps it inside the asset.
 * A sound the importer cannot read is reported by it and left out: its event still fires, silently.
 */
static void ImportSounds(UZuriFile* File, FFeedbackContext* Warn)
{
	USoundFactory* Factory = NewObject<USoundFactory>();
	Factory->SuppressImportDialogs();
	for (const TPair<uint32, TArray<uint8>>& Encoded : File->GetEncodedSounds())
	{
		const uint8* Bytes = Encoded.Value.GetData();
		// The engine reads WAV itself. It converts anything else first, where the editor has a converter (see USoundFactory).
		const TCHAR* Type = Encoded.Value.Num() >= 4 && FMemory::Memcmp(Bytes, "RIFF", 4) == 0 ? TEXT("WAV") : TEXT("");
		// A new name each time: on a reimport the old wave may be playing, and is collected once nothing refers to it.
		const FName Name = MakeUniqueObjectName(File, USoundWave::StaticClass(), TEXT("Sound"));
		if (USoundWave* Wave = Cast<USoundWave>(Factory->FactoryCreateBinary(USoundWave::StaticClass(), File, Name, File->GetMaskedFlags(RF_PropagateToSubObjects), nullptr, Type, Bytes, Bytes + Encoded.Value.Num(), Warn)))
		{
			File->Sounds.Add(Encoded.Key, Wave);
		}
	}
}

/**
 * Makes a material of each shader asset's HLSL (zuri build's, for the engines), kept inside the asset:
 * unlit, its emissive the paint's color, or its alpha as gray where ZuriAlpha is 1 (Zuri::DrawShaderPaint
 * draws both). The HLSL goes into the material's shader through two Custom expressions: the first
 * closes its own function to leave the paint's functions and types at the top level, and the second,
 * which takes the first's value so that it is written after it, calls `shade`. A shader asset built
 * before 2026-12-09, or one the material will not compile, is reported and left out (its color).
 */
static void MakeShaderMaterials(UZuriFile* File, FFeedbackContext* Warn)
{
	// (One not kept, a failed one or the last import's, goes from the asset's package: never saved or cooked.)
	const auto Drop = [](UMaterial* Material)
	{
		Material->ClearFlags(RF_Standalone | RF_Public);
		Material->Rename(nullptr, GetTransientPackage(), REN_DontCreateRedirectors | REN_NonTransactional);
		Material->MarkAsGarbage();
	};
	TArray<UMaterial*> Old;
	ForEachObjectWithOuter(File, [&Old](UObject* Inner) { if (UMaterial* Material = Cast<UMaterial>(Inner)) { Old.Add(Material); } }, false);
	for (UMaterial* Material : Old)
	{
		Drop(Material);
	}
	File->ShaderMaterials.Reset();
	const FString Values = TEXT("\nfloat4 zuri_values[2];\n");
	for (const TPair<uint32, FString>& Shader : File->GetShaderHlsl())
	{
		// (Without its entry and the values it reads, which the material gives `zuri` instead.)
		const int32 Entry = Shader.Value.Find(TEXT("float4 zuri_fragment("), ESearchCase::CaseSensitive);
		if (Entry == INDEX_NONE || !Shader.Value.Contains(Values, ESearchCase::CaseSensitive))
		{
			Warn->Logf(ELogVerbosity::Warning, TEXT("Zuri: shader asset %u of %s has no HLSL Unreal takes (a file built before 2026-12-09?): build it again with zuri build. Its paints show their own color."), Shader.Key, *File->GetName());
			continue;
		}
		const FString Hlsl = Shader.Value.Left(Entry).Replace(*Values, TEXT("\n"), ESearchCase::CaseSensitive);

		UMaterial* Material = NewObject<UMaterial>(File, MakeUniqueObjectName(File, UMaterial::StaticClass(), TEXT("ShaderPaint")), File->GetMaskedFlags(RF_PropagateToSubObjects));
		Material->MaterialDomain = MD_Surface;
		Material->BlendMode = BLEND_Opaque;
		Material->SetShadingModel(MSM_Unlit);
		const auto Add = [Material](auto* Expression)
		{
			Material->GetExpressionCollection().AddExpression(Expression);
			return Expression;
		};
		UMaterialExpressionCustom* Globals = Add(NewObject<UMaterialExpressionCustom>(Material));
		Globals->OutputType = CMOT_Float1;
		Globals->Inputs.Reset();
		Globals->Code = TEXT("return 0;\n}\n") + Hlsl + TEXT("\nvoid ZuriGlobalsEnd()\n{");
		UMaterialExpressionTextureCoordinate* Uv = Add(NewObject<UMaterialExpressionTextureCoordinate>(Material));
		UMaterialExpressionVectorParameter* View = Add(NewObject<UMaterialExpressionVectorParameter>(Material));
		View->ParameterName = TEXT("ZuriView");
		UMaterialExpressionVectorParameter* Params = Add(NewObject<UMaterialExpressionVectorParameter>(Material));
		Params->ParameterName = TEXT("ZuriParams");
		UMaterialExpressionScalarParameter* Alpha = Add(NewObject<UMaterialExpressionScalarParameter>(Material));
		Alpha->ParameterName = TEXT("ZuriAlpha");
		UMaterialExpressionCustom* Shade = Add(NewObject<UMaterialExpressionCustom>(Material));
		Shade->OutputType = CMOT_Float3;
		Shade->Inputs.Reset();
		// (A vector parameter's RGBA is its output 5.)
		const auto Input = [Shade](const TCHAR* Name, UMaterialExpression* From, int32 Output)
		{
			FCustomInput& In = Shade->Inputs.AddDefaulted_GetRef();
			In.InputName = Name;
			In.Input.Expression = From;
			In.Input.OutputIndex = Output;
		};
		Input(TEXT("G"), Globals, 0);
		Input(TEXT("UV"), Uv, 0);
		Input(TEXT("View"), View, 5);
		Input(TEXT("Params"), Params, 5);
		Input(TEXT("Alpha"), Alpha, 0);
		Shade->Code = TEXT("zuri = ConstructZuri(View.xy, View.z, 0.0, Params);\nfloat4 c = shade(UV);\nreturn lerp(c.rgb, c.aaa, Alpha) + G;");
		Material->GetEditorOnlyData()->EmissiveColor.Expression = Shade;
		Material->PostEditChange();

		FMaterialResource* Resource = Material->GetMaterialResource(GMaxRHIShaderPlatform);
		if (Resource)
		{
			Resource->FinishCompilation();
		}
		if (!Resource || !Resource->GetCompileErrors().IsEmpty())
		{
			Warn->Logf(ELogVerbosity::Warning, TEXT("Zuri: shader asset %u of %s does not compile as a material: %s. Its paints show their own color."), Shader.Key, *File->GetName(), Resource ? *FString::Join(Resource->GetCompileErrors(), TEXT("; ")) : TEXT("no resource"));
			Drop(Material);
			continue;
		}
		File->ShaderMaterials.Add(Shader.Key, Material);
	}
}

UZuriFileFactory::UZuriFileFactory()
{
	SupportedClass = UZuriFile::StaticClass();
	Formats.Add(TEXT("zur;Zuri file"));
	bEditorImport = true;
}

UObject* UZuriFileFactory::FactoryCreateBinary(UClass* InClass, UObject* InParent, FName InName, EObjectFlags Flags, UObject* Context, const TCHAR* Type, const uint8*& Buffer, const uint8* BufferEnd, FFeedbackContext* Warn)
{
	UZuriFile* File = NewObject<UZuriFile>(InParent, InClass, InName, Flags);
	if (!File->SetData(TArray<uint8>(Buffer, static_cast<int32>(BufferEnd - Buffer))))
	{
		Warn->Logf(ELogVerbosity::Error, TEXT("%s is not a valid Zuri file; LogZuri has the reason."), *GetCurrentFilename());
		File->MarkAsGarbage();
		return nullptr;
	}
	ImportSounds(File, Warn);
	MakeShaderMaterials(File, Warn);
	File->AssetImportData->Update(GetCurrentFilename());
	return File;
}

bool UZuriFileFactory::CanReimport(UObject* Obj, TArray<FString>& OutFilenames)
{
	const UZuriFile* File = Cast<UZuriFile>(Obj);
	if (!File || !File->AssetImportData)
	{
		return false;
	}
	File->AssetImportData->ExtractFilenames(OutFilenames);
	return true;
}

void UZuriFileFactory::SetReimportPaths(UObject* Obj, const TArray<FString>& NewReimportPaths)
{
	UZuriFile* File = Cast<UZuriFile>(Obj);
	if (File && File->AssetImportData && NewReimportPaths.Num() == 1)
	{
		File->AssetImportData->UpdateFilenameOnly(NewReimportPaths[0]);
	}
}

EReimportResult::Type UZuriFileFactory::Reimport(UObject* Obj)
{
	UZuriFile* File = Cast<UZuriFile>(Obj);
	if (!File || !File->AssetImportData)
	{
		return EReimportResult::Failed;
	}

	const FString Filename = File->AssetImportData->GetFirstFilename();
	TArray<uint8> Bytes;
	if (!FFileHelper::LoadFileToArray(Bytes, *Filename) || !File->SetData(MoveTemp(Bytes)))
	{
		return EReimportResult::Failed;
	}
	ImportSounds(File, GWarn);
	MakeShaderMaterials(File, GWarn);
	File->AssetImportData->Update(Filename);
	File->MarkPackageDirty();
	return EReimportResult::Succeeded;
}
