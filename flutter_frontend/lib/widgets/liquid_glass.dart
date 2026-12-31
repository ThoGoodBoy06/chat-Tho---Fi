import 'package:flutter/material.dart';

/// Static lens highlights. No blur shader per button or scrolling row.
BoxDecoration lens(bool dark,
    {double radius = 28, bool selected = false, Color? tint}) {
  final stops = selected
      ? (dark
          ? [0xEB315480, 0xEA1C3861, 0xF34B649A]
          : [0xE8D5EBFF, 0xC1AED4FF, 0xC9CFD9FF])
      : (dark
          ? [0xEC394B6A, 0xDA1A2841, 0xE9313B55]
          : [0xF5FFFFFF, 0xC7EAF2FF, 0xE6FFFFFF]);
  return BoxDecoration(
    gradient: LinearGradient(
        begin: Alignment.topLeft,
        end: Alignment.bottomRight,
        colors: [
          for (final value in stops)
            Color.lerp(Color(value), tint, tint == null ? 0 : .16)!
        ]),
    borderRadius: BorderRadius.circular(radius),
    border: Border.all(
        color: dark ? const Color(0x55C5E2FF) : const Color(0xEEFFFFFF),
        width: 1.2),
    boxShadow: [
      BoxShadow(
          color: dark ? const Color(0x47050B15) : const Color(0x1C274E9E),
          blurRadius: selected ? 8 : 15,
          offset: const Offset(0, 4)),
      const BoxShadow(color: Color(0x1528559C), blurRadius: 2),
    ],
  );
}

class GlassSky extends StatelessWidget {
  const GlassSky({super.key, required this.child});
  final Widget child;
  @override
  Widget build(BuildContext context) => CustomPaint(
        painter: _SkyPainter(Theme.of(context).brightness == Brightness.dark),
        child: child,
      );
}

class _SkyPainter extends CustomPainter {
  const _SkyPainter(this.dark);
  final bool dark;
  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    final rect = Offset.zero & size;
    final paint = Paint()
      ..shader = LinearGradient(
              begin: Alignment.topLeft,
              end: Alignment.bottomRight,
              colors: dark
                  ? const [
                      Color(0xFF101A2E),
                      Color(0xFF233D67),
                      Color(0xFF111D35)
                    ]
                  : const [
                      Color(0xFFFBFCFF),
                      Color(0xFFDFEBFF),
                      Color(0xFFF2F6FF)
                    ])
          .createShader(rect);
    canvas.drawRect(rect, paint);
    final wave = Path()
      ..moveTo(0, h * .33)
      ..cubicTo(w * .33, h * .04, w * .65, h * 1.26, w, h * .48)
      ..lineTo(w, h)
      ..lineTo(0, h)
      ..close();
    paint.shader = LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: dark
                ? const [Color(0x444480EB), Color(0xFF0F172A)]
                : const [Color(0x754D93FF), Colors.white])
        .createShader(rect);
    canvas.drawPath(wave, paint);
    canvas.drawPath(
        wave,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = .8
          ..color = Colors.white.withOpacity(dark ? .09 : .52));
  }

  @override
  bool shouldRepaint(_SkyPainter oldDelegate) => dark != oldDelegate.dark;
}
