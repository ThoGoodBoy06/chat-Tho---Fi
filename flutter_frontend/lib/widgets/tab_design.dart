import 'liquid_glass.dart';
import 'package:flutter/cupertino.dart'
    show CupertinoIcons, CupertinoSlidingSegmentedControl;
import 'package:flutter/material.dart';
import '../theme/app_typography.dart';

/// Shared hierarchy for the five workspaces; actions retain their own semantics.
class TabHeading extends StatelessWidget {
  const TabHeading(
      {super.key,
      required this.title,
      this.showBrand = false,
      this.actions = const [],
      this.brandActions = const []});
  final String title;
  final bool showBrand;
  final List<Widget> actions, brandActions;

  @override
  Widget build(BuildContext context) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    Widget actionsGroup(List<Widget> buttons) => Container(
          decoration: lens(dark),
          child: IconButtonTheme(
            data: IconButtonThemeData(
                style: IconButton.styleFrom(
                    minimumSize: const Size.square(44),
                    foregroundColor:
                        dark ? Colors.white : const Color(0xFF22324B))),
            child: Row(mainAxisSize: MainAxisSize.min, children: buttons),
          ),
        );
    return GlassSky(
        child: Padding(
      padding: const EdgeInsets.fromLTRB(17, 12, 15, 13),
      child: Column(children: [
        if (showBrand)
          Row(children: [
            Image.asset('assets/tho_fi_logo_transparent.png',
                scale: 1, width: 25, height: 25),
            const SizedBox(width: 7),
            const Expanded(
                child: FittedBox(
                    fit: BoxFit.scaleDown,
                    alignment: Alignment.centerLeft,
                    child: Text('FlashChat',
                        style: TextStyle(
                            fontSize: 19,
                            letterSpacing: -.65,
                            fontWeight: FontWeight.w800,
                            color: Color(0xFF2373FA))))),
            actionsGroup(brandActions),
          ]),
        if (showBrand) const SizedBox(height: 10),
        if (title.isNotEmpty)
          Row(children: [
            Expanded(
                child: Align(
                    alignment: Alignment.centerLeft,
                    child: FittedBox(
                        fit: BoxFit.scaleDown,
                        child: Text(title,
                            style: AppTypography.workspaceTitle.copyWith(
                                color: dark
                                    ? Colors.white
                                    : const Color(0xFF101B31)))))),
            if (showBrand)
              ...actions
            else
              actionsGroup([...brandActions, ...actions]),
          ]),
      ]),
    ));
  }
}

class WorkspaceSwitch extends StatelessWidget {
  const WorkspaceSwitch(
      {super.key,
      required this.labels,
      required this.selected,
      required this.onSelect});
  final List<String> labels;
  final int selected;
  final ValueChanged<int> onSelect;
  @override
  Widget build(BuildContext context) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
      child: Container(
          decoration: lens(dark, radius: 17),
          width: double.infinity,
          child: CupertinoSlidingSegmentedControl<int>(
            groupValue: selected,
            backgroundColor: Colors.transparent,
            thumbColor: dark ? const Color(0xFF3A4A65) : Colors.white,
            padding: const EdgeInsets.all(3),
            onValueChanged: (i) {
              if (i != null) onSelect(i);
            },
            children: {
              for (int i = 0; i < labels.length; i++)
                i: SizedBox(
                    height: 32,
                    child: Center(
                        child: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: Text(labels[i],
                                style: TextStyle(
                                    fontFamily: AppTypography.family,
                                    fontSize: 13,
                                    fontWeight: selected == i
                                        ? FontWeight.w700
                                        : FontWeight.w500,
                                    color: dark
                                        ? Colors.white
                                        : selected == i
                                            ? const Color(0xFF135ADC)
                                            : const Color(0xFF536176)))))),
            },
          )),
    );
  }
}

class TabSearch extends StatelessWidget {
  const TabSearch(
      {super.key,
      required this.controller,
      required this.hint,
      required this.onChanged});
  final TextEditingController controller;
  final String hint;
  final ValueChanged<String> onChanged;
  @override
  Widget build(BuildContext context) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    final border = OutlineInputBorder(
        borderRadius: BorderRadius.circular(26), borderSide: BorderSide.none);
    return Padding(
        padding: const EdgeInsets.fromLTRB(16, 2, 16, 12),
        child: DecoratedBox(
            decoration: lens(dark),
            child: TextField(
              controller: controller,
              onChanged: onChanged,
              style: AppTypography.body,
              decoration: InputDecoration(
                hintText: hint,
                isDense: true,
                prefixIcon: const Icon(CupertinoIcons.search, size: 21),
                suffixIcon: controller.text.isEmpty
                    ? null
                    : IconButton(
                        tooltip: 'Xóa tìm kiếm',
                        icon: const Icon(Icons.close_rounded, size: 18),
                        onPressed: () {
                          controller.clear();
                          onChanged('');
                        }),
                filled: false,
                contentPadding:
                    const EdgeInsets.symmetric(horizontal: 16, vertical: 11),
                border: border,
                enabledBorder: border,
                focusedBorder: border.copyWith(
                    borderSide: BorderSide(
                        color: Theme.of(context).colorScheme.primary,
                        width: 1.5)),
              ),
            )));
  }
}

class AiWelcome extends StatelessWidget {
  const AiWelcome({super.key, required this.onPrompt});
  final ValueChanged<String> onPrompt;
  @override
  Widget build(BuildContext context) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    const prompts = [
      (
        'Viết một lời chúc',
        'Dành cho một người đặc biệt',
        Icons.edit_outlined,
        'Giúp tôi viết một lời chúc sinh nhật ấm áp cho bạn thân.'
      ),
      (
        'Giải thích dễ hiểu',
        'Biến điều phức tạp thành đơn giản',
        Icons.lightbulb_outline_rounded,
        'Giải thích trí tuệ nhân tạo bằng ví dụ dễ hiểu trong cuộc sống.'
      ),
      (
        'Lên ý tưởng mới',
        'Cho công việc và cuộc sống mỗi ngày',
        Icons.auto_awesome_outlined,
        'Gợi ý cho tôi một vài hoạt động sáng tạo vào cuối tuần.'
      ),
    ];
    return ListView(
        padding: const EdgeInsets.fromLTRB(24, 24, 24, 20),
        children: [
          Center(
              child: Container(
                  width: 92,
                  height: 92,
                  decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      gradient: const LinearGradient(
                          begin: Alignment.topLeft,
                          end: Alignment.bottomRight,
                          colors: [
                            Color(0xFF54DAED),
                            Color(0xFF3977FF),
                            Color(0xFF9258ED)
                          ]),
                      boxShadow: [
                        BoxShadow(
                            color: const Color(0xFF5972FB).withOpacity(.26),
                            blurRadius: 32,
                            offset: const Offset(0, 10))
                      ]),
                  child: const Icon(CupertinoIcons.sparkles,
                      size: 46, color: Colors.white))),
          const SizedBox(height: 23),
          const Text('Hôm nay mình giúp gì cho bạn?',
              textAlign: TextAlign.center, style: AppTypography.welcomeTitle),
          const SizedBox(height: 8),
          Text('Chọn một gợi ý hoặc đặt câu hỏi của bạn.',
              textAlign: TextAlign.center,
              style: AppTypography.supporting.copyWith(color: muted)),
          const SizedBox(height: 24),
          for (final prompt in prompts)
            Padding(
              padding: const EdgeInsets.only(bottom: 10),
              child: DecoratedBox(
                  decoration: lens(dark, radius: 20),
                  child: Material(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(16),
                      child: InkWell(
                        borderRadius: BorderRadius.circular(16),
                        onTap: () => onPrompt(prompt.$4),
                        child: Padding(
                            padding: const EdgeInsets.all(13),
                            child: Row(children: [
                              Container(
                                  width: 40,
                                  height: 40,
                                  decoration: BoxDecoration(
                                      borderRadius: BorderRadius.circular(14),
                                      color: const [
                                        Color(0xFF236EF3),
                                        Color(0xFF8055DF),
                                        Color(0xFF008675)
                                      ][prompts.indexOf(prompt)]),
                                  child: Icon(prompt.$3,
                                      color: Colors.white, size: 21)),
                              const SizedBox(width: 14),
                              Expanded(
                                  child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: [
                                    Text(prompt.$1,
                                        style: AppTypography.listTitle),
                                    const SizedBox(height: 4),
                                    Text(prompt.$2,
                                        style: AppTypography.supporting
                                            .copyWith(color: muted)),
                                  ])),
                              Icon(Icons.chevron_right_rounded,
                                  color: muted, size: 19)
                            ])),
                      ))),
            ),
        ]);
  }
}
