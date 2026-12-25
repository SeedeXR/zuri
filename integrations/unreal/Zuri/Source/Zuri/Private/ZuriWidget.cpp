#include "ZuriWidget.h"

#include "SZuriWidget.h"
#include "ZuriFile.h"

#define LOCTEXT_NAMESPACE "Zuri"

UZuriInstance* UZuriWidget::GetInstance()
{
	if (!Instance && File)
	{
		Instance = UZuriInstance::Create(this, File, Artboard);
		if (Instance)
		{
			Instance->OnZuriEvent.AddDynamic(this, &UZuriWidget::HandleZuriEvent);
			Instance->SetFit(Fit);
			Instance->SetAlignment(Alignment);
			Instance->bMuted = bMuted;
			Instance->bOpenUrls = bOpenUrls;
			// An empty name plays the default, which a new instance is already doing.
			Instance->Play(PlayName);
		}
	}
	return Instance;
}

void UZuriWidget::ResetInstance()
{
	if (Instance)
	{
		Instance->OnZuriEvent.RemoveDynamic(this, &UZuriWidget::HandleZuriEvent);
		Instance->StopLoops();
		Instance = nullptr;
	}
}

void UZuriWidget::SetFile(UZuriFile* InFile, const FString& InArtboard, const FString& InPlayName)
{
	File = InFile;
	Artboard = InArtboard;
	PlayName = InPlayName;
	ResetInstance();
	if (MyWidget)
	{
		MyWidget->SetInstance(GetInstance());
	}
}

void UZuriWidget::SetFit(EZuriFit InFit)
{
	Fit = InFit;
	if (Instance)
	{
		Instance->SetFit(Fit);
	}
}

void UZuriWidget::SetAlignment(EZuriAlignment InAlignment)
{
	Alignment = InAlignment;
	if (Instance)
	{
		Instance->SetAlignment(Alignment);
	}
}

void UZuriWidget::HandleZuriEvent(FName EventName)
{
	OnZuriEvent.Broadcast(EventName);
}

TSharedRef<SWidget> UZuriWidget::RebuildWidget()
{
	MyWidget = SNew(SZuriWidget).IsFocusable(IsFocusable);
	return MyWidget.ToSharedRef();
}

void UZuriWidget::SynchronizeProperties()
{
	Super::SynchronizeProperties();
	SetFit(Fit);
	SetAlignment(Alignment);
	if (MyWidget)
	{
		MyWidget->SetInstance(GetInstance());
	}
}

void UZuriWidget::ReleaseSlateResources(bool bReleaseChildren)
{
	Super::ReleaseSlateResources(bReleaseChildren);
	if (MyWidget)
	{
		// (A press still open leaves: no release will come through this widget.)
		MyWidget->SetInstance(nullptr);
	}
	MyWidget.Reset();
	// (Off the screen, what it plays over and over stops: shown again, its next Advance plays it again.)
	if (Instance)
	{
		Instance->HushLoops();
	}
}

#if WITH_EDITOR
const FText UZuriWidget::GetPaletteCategory()
{
	return LOCTEXT("PaletteCategory", "Zuri");
}

void UZuriWidget::PostEditChangeProperty(FPropertyChangedEvent& PropertyChangedEvent)
{
	// Super synchronizes the properties, which starts an instance from the edited ones.
	ResetInstance();
	Super::PostEditChangeProperty(PropertyChangedEvent);
}
#endif

#undef LOCTEXT_NAMESPACE
