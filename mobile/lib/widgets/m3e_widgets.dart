import 'package:material_ui/material_ui.dart';

/// Expressive AOSP-style large editorial page header (`30sp`, bold, tight tracking).
class M3ePageHeader extends StatelessWidget {
  final String title;
  final String? subtitle;
  final Widget? trailing;

  const M3ePageHeader({
    super.key,
    required this.title,
    this.subtitle,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 10, 20, 8),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: Theme.of(context).textTheme.headlineMedium?.copyWith(
                        fontSize: 30,
                        fontWeight: FontWeight.w700,
                        letterSpacing: -0.6,
                        height: 1.15,
                        color: scheme.onSurface,
                      ),
                ),
                if (subtitle != null && subtitle!.isNotEmpty) ...[
                  const SizedBox(height: 4),
                  Text(
                    subtitle!,
                    style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                ],
              ],
            ),
          ),
          if (trailing != null) ...[
            const SizedBox(width: 12),
            trailing!,
          ],
        ],
      ),
    );
  }
}

/// Clean Android 16/17 AOSP section header in `colorScheme.primary`.
class M3eSectionHeader extends StatelessWidget {
  final String title;
  final Widget? trailing;

  const M3eSectionHeader({
    super.key,
    required this.title,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 20, 20, 8),
      child: Row(
        children: [
          Expanded(
            child: Text(
              title,
              style: Theme.of(context).textTheme.labelLarge?.copyWith(
                    color: scheme.primary,
                    fontWeight: FontWeight.w600,
                    letterSpacing: 0.15,
                  ),
            ),
          ),
          ?trailing,
        ],
      ),
    );
  }
}

/// Returns expressive asymmetric radii for Android 16/17 segmented list groups.
BorderRadius m3eGroupItemRadius(int index, int count) {
  if (count <= 1) {
    return BorderRadius.circular(24);
  }
  if (index == 0) {
    return const BorderRadius.vertical(
      top: Radius.circular(24),
      bottom: Radius.circular(6),
    );
  }
  if (index == count - 1) {
    return const BorderRadius.vertical(
      top: Radius.circular(6),
      bottom: Radius.circular(24),
    );
  }
  return BorderRadius.circular(6);
}

/// Vertical stack of tonal items separated by 2.5dp gaps with AOSP segmented radii.
class M3eGroupedList extends StatelessWidget {
  final List<Widget> items;
  final EdgeInsetsGeometry padding;
  final double gap;
  final Color? itemColor;

  const M3eGroupedList({
    super.key,
    required this.items,
    this.padding = const EdgeInsets.symmetric(horizontal: 16),
    this.gap = 2.5,
    this.itemColor,
  });

  @override
  Widget build(BuildContext context) {
    if (items.isEmpty) return const SizedBox.shrink();
    final scheme = Theme.of(context).colorScheme;
    final bg = itemColor ??
        (scheme.brightness == Brightness.dark
            ? scheme.surfaceContainerHigh
            : scheme.surfaceContainer);

    return Padding(
      padding: padding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (var i = 0; i < items.length; i++) ...[
            if (i > 0) SizedBox(height: gap),
            Material(
              color: bg,
              borderRadius: m3eGroupItemRadius(i, items.length),
              clipBehavior: Clip.antiAlias,
              child: items[i],
            ),
          ],
        ],
      ),
    );
  }
}

/// Single interactive or informational row inside an [M3eGroupedList].
class M3eGroupedTile extends StatelessWidget {
  final Widget? leading;
  final Widget title;
  final Widget? subtitle;
  final Widget? trailing;
  final VoidCallback? onTap;
  final bool selected;
  final EdgeInsetsGeometry contentPadding;

  const M3eGroupedTile({
    super.key,
    this.leading,
    required this.title,
    this.subtitle,
    this.trailing,
    this.onTap,
    this.selected = false,
    this.contentPadding =
        const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final fg = selected ? scheme.onSecondaryContainer : scheme.onSurface;
    final subFg =
        selected ? scheme.onSecondaryContainer : scheme.onSurfaceVariant;

    final body = Padding(
      padding: contentPadding,
      child: Row(
        children: [
          if (leading != null) ...[
            IconTheme(
              data: IconThemeData(
                color: selected
                    ? scheme.onSecondaryContainer
                    : scheme.onSurfaceVariant,
                size: 22,
              ),
              child: leading!,
            ),
            const SizedBox(width: 14),
          ],
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                DefaultTextStyle.merge(
                  style: TextStyle(
                    fontSize: 15,
                    fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
                    color: fg,
                  ),
                  child: title,
                ),
                if (subtitle != null) ...[
                  const SizedBox(height: 2),
                  DefaultTextStyle.merge(
                    style: TextStyle(
                      fontSize: 12.5,
                      color: subFg,
                      height: 1.35,
                    ),
                    child: subtitle!,
                  ),
                ],
              ],
            ),
          ),
          if (trailing != null) ...[
            const SizedBox(width: 10),
            trailing!,
          ],
        ],
      ),
    );

    final content = selected
        ? ColoredBox(color: scheme.secondaryContainer, child: body)
        : body;

    if (onTap == null) return content;
    return InkWell(onTap: onTap, child: content);
  }
}

class M3eNavDestination {
  final IconData icon;
  final IconData selectedIcon;
  final String label;

  const M3eNavDestination({
    required this.icon,
    required this.selectedIcon,
    required this.label,
  });
}

/// Floating capsule navigation toolbar inspired by Android 16/17 M3 Expressive.
class M3eFloatingNavBar extends StatelessWidget {
  final int selectedIndex;
  final ValueChanged<int> onDestinationSelected;
  final List<M3eNavDestination> destinations;

  const M3eFloatingNavBar({
    super.key,
    required this.selectedIndex,
    required this.onDestinationSelected,
    required this.destinations,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = scheme.brightness == Brightness.dark;

    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 6, 20, 14),
        child: Material(
          color: isDark
              ? scheme.surfaceContainerHigh
              : scheme.surfaceContainerLow,
          elevation: 4,
          shadowColor: scheme.shadow.withValues(alpha: isDark ? 0.45 : 0.18),
          borderRadius: BorderRadius.circular(32),
          clipBehavior: Clip.antiAlias,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
            child: Row(
              children: [
                for (var i = 0; i < destinations.length; i++)
                  Expanded(
                    child: _FloatingNavItem(
                      destination: destinations[i],
                      selected: i == selectedIndex,
                      onTap: () => onDestinationSelected(i),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _FloatingNavItem extends StatelessWidget {
  final M3eNavDestination destination;
  final bool selected;
  final VoidCallback onTap;

  const _FloatingNavItem({
    required this.destination,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return InkWell(
      borderRadius: BorderRadius.circular(26),
      onTap: onTap,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 280),
        curve: Curves.easeOutBack,
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
        decoration: BoxDecoration(
          color: selected ? scheme.secondaryContainer : Colors.transparent,
          borderRadius: BorderRadius.circular(26),
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              selected ? destination.selectedIcon : destination.icon,
              size: 21,
              color: selected
                  ? scheme.onSecondaryContainer
                  : scheme.onSurfaceVariant,
            ),
            const SizedBox(height: 2),
            Text(
              destination.label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 11,
                fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                color: selected
                    ? scheme.onSecondaryContainer
                    : scheme.onSurfaceVariant,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
