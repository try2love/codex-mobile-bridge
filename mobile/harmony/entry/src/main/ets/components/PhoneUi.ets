import { common } from '@kit.AbilityKit';
import { util } from '@kit.ArkTS';

// Native shell primitives. Artwork, palette and translations are generated from
// the existing mobile resources; auth and page lifecycle remain in their owners.
export class PhoneStyle {
  private static light: Record<string, string> = {};
  private static dark: Record<string, string> = {};
  private static english: Record<string, string> = {};
  static init(context: common.Context): void {
    const read = (name: string): Record<string, string> => JSON.parse(util.TextDecoder.create('utf-8').decodeToString(
      context.resourceManager.getRawFileContentSync('generated/ui/' + name + '.json'))) as Record<string, string>;
    PhoneStyle.light = read('light'); PhoneStyle.dark = read('dark'); PhoneStyle.english = read('en');
  }
  static color(name: string, dark: boolean): string { return (dark ? PhoneStyle.dark : PhoneStyle.light)[name] || '#777777'; }
  static text(value: string, language: string): string { return language === 'en' ? PhoneStyle.english[value] || value : value; }
}

@Component
export struct PhoneIcon {
  @Prop name: string = 'chevron';
  @Prop iconSize: number = 24;
  @StorageLink('phoneDark') dark: boolean = false;
  build() {
    Image($rawfile('generated/ui/' + (this.dark ? 'dark/' : 'light/') + this.name + '.svg'))
      .width(this.iconSize).height(this.iconSize).objectFit(ImageFit.Contain).accessibilityLevel('no')
  }
}

@Component
export struct PhoneIconButton {
  @Prop icon: string = 'back';
  @Prop label: string = '返回';
  action: () => void = () => {};
  @Prop available: boolean = true;
  @StorageLink('phoneLanguage') language: string = 'zh';
  build() {
    Button({ type: ButtonType.Normal }) { PhoneIcon({ name: this.icon }) }
      .backgroundColor(Color.Transparent).borderRadius(12).width(48).height(48).enabled(this.available)
      .accessibilityText(PhoneStyle.text(this.label, this.language)).onClick(this.action)
      .id('phone-action:' + this.label)
  }
}

@Component
export struct PhoneHeader {
  @Prop title: string = '';
  close: () => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  build() {
    Row({ space: 4 }) {
      PhoneIconButton({ action: this.close })
      Text(PhoneStyle.text(this.title, this.language)).fontSize(20).fontWeight(FontWeight.Medium)
        .fontColor(PhoneStyle.color('text', this.dark)).layoutWeight(1)
    }.width('100%').constraintSize({ minHeight: 60 }).padding({ left: 8, right: 20, top: 4, bottom: 4 })
      .backgroundColor(PhoneStyle.color('surface', this.dark))
  }
}

@Component
export struct PhoneAction {
  @Prop label: string = '';
  @Prop primary: boolean = false;
  @Prop danger: boolean = false;
  @Prop available: boolean = true;
  @Prop compact: boolean = false;
  @Prop plain: boolean = false;
  action: () => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  build() {
    Button({ type: ButtonType.Normal }) {
      Text(PhoneStyle.text(this.label, this.language)).fontSize(this.compact ? 14 : 16)
        .textAlign(TextAlign.Center).maxLines(2).width('100%')
        .fontColor(PhoneStyle.color(this.primary ? 'surface' : this.danger ? 'danger' : this.plain ? 'muted' : 'text', this.dark))
    }.width('100%').constraintSize({ minHeight: this.compact ? 48 : 54 })
      .padding({ left: 12, right: 12, top: 10, bottom: 10 }).borderRadius(12)
      .backgroundColor(this.plain ? Color.Transparent : PhoneStyle.color(this.primary ? 'text' : 'pressed', this.dark))
      .enabled(this.available).onClick(this.action).accessibilityText(PhoneStyle.text(this.label, this.language))
      .id('phone-action:' + this.label)
  }
}

@Component
export struct PhoneRow {
  @Prop detail: string = '';
  @Prop label: string = '';
  @Prop value: string = '';
  @Prop icon: string = '';
  @Prop danger: boolean = false;
  @Prop available: boolean = true;
  action: () => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  build() {
    Button({ type: ButtonType.Normal }) {
      Row({ space: 12 }) {
        if (this.icon) { PhoneIcon({ name: this.icon, iconSize: 22 }) }
        Column({ space: 4 }) {
          Text(PhoneStyle.text(this.label, this.language)).fontSize(15)
            .fontColor(PhoneStyle.color(this.danger ? 'danger' : 'text', this.dark))
          if (this.detail) { Text(this.detail).fontSize(13).fontColor(PhoneStyle.color('muted', this.dark)) }
        }.alignItems(HorizontalAlign.Start).layoutWeight(1)
        if (this.value) {
          Text(PhoneStyle.text(this.value, this.language)).fontSize(13).constraintSize({ maxWidth: '42%' })
            .fontColor(PhoneStyle.color('muted', this.dark))
        }
        PhoneIcon({ name: 'chevron', iconSize: 24 })
      }.width('100%').constraintSize({ minHeight: 56 }).padding({ left: 16, right: 16, top: 14, bottom: 14 })
    }.width('100%').backgroundColor(PhoneStyle.color('surface', this.dark)).borderRadius(0)
      .enabled(this.available).onClick(this.action).id('phone-action:' + this.label)
  }
}

@Component
export struct PhoneToggle {
  @Prop label: string = '';
  @Prop detail: string = '';
  @Prop checked: boolean = false;
  @Prop available: boolean = true;
  change: (value: boolean) => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  build() {
    Row({ space: 12 }) {
      Column({ space: 3 }) {
        Text(PhoneStyle.text(this.label, this.language)).fontSize(15).fontColor(PhoneStyle.color('text', this.dark))
        if (this.detail && this.detail !== this.label) {
          Text(PhoneStyle.text(this.detail, this.language)).fontSize(12).fontColor(PhoneStyle.color('muted', this.dark))
            .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
        }
      }.layoutWeight(1).alignItems(HorizontalAlign.Start)
      Toggle({ type: ToggleType.Switch, isOn: this.checked }).selectedColor(PhoneStyle.color('accent', this.dark))
        .enabled(this.available).accessibilityText(PhoneStyle.text(this.label, this.language)).id('phone-toggle:' + this.label).onChange(this.change)
    }.width('100%').constraintSize({ minHeight: 56 }).padding({ left: 16, right: 16, top: 6, bottom: 6 })
      .backgroundColor(PhoneStyle.color('surface', this.dark))
  }
}

@Component
export struct PhoneSection {
  @Prop label: string = '';
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  build() {
    Text(PhoneStyle.text(this.label, this.language)).fontSize(12).fontColor(PhoneStyle.color('muted', this.dark))
      .width('100%').padding({ left: 16, right: 16, bottom: 8, top: 8 })
  }
}

@Component
export struct PhoneDivider {
  @StorageLink('phoneDark') dark: boolean = false;
  build() { Divider().strokeWidth(0.5).color(PhoneStyle.color('line', this.dark)).margin({ left: 16, right: 16 }) }
}

@Component
export struct PhoneField {
  @Prop label: string = '';
  @Prop value: string = '';
  @Prop placeholder: string = '';
  @Prop secret: boolean = false;
  @Prop available: boolean = true;
  change: (value: string) => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  build() {
    Column({ space: 8 }) {
      Text(PhoneStyle.text(this.label, this.language)).fontSize(13).width('100%').fontColor(PhoneStyle.color('muted', this.dark))
      TextInput({ text: this.value, placeholder: this.placeholder }).type(this.secret ? InputType.Password : InputType.Normal)
        .fontSize(16).fontColor(PhoneStyle.color('text', this.dark)).backgroundColor(PhoneStyle.color('surface', this.dark))
        .border({ width: 1, color: PhoneStyle.color('line', this.dark), radius: 8 }).height(48).padding({ left: 12, right: 12 })
        .enabled(this.available).accessibilityText(PhoneStyle.text(this.label, this.language)).id('phone-field:' + this.label).onChange(this.change)
    }.width('100%').padding({ left: 16, right: 16, top: 12, bottom: 12 }).borderRadius(12)
      .backgroundColor(PhoneStyle.color('surface', this.dark))
  }
}
