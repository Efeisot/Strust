import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';

enum _ConversationAction { pin, rename, exportMarkdown, delete }

/// Material 3 NavigationDrawer presenting searchable, grouped chat history.
class ChatHistoryDrawer extends StatefulWidget {
  final List<Conversation> conversations;
  final String activeConversationId;
  final VoidCallback onNewConversation;
  final ValueChanged<String> onSelectConversation;
  final ValueChanged<String> onTogglePin;
  final void Function(String id, String title) onRenameConversation;
  final ValueChanged<String> onDeleteConversation;

  const ChatHistoryDrawer({
    super.key,
    required this.conversations,
    required this.activeConversationId,
    required this.onNewConversation,
    required this.onSelectConversation,
    required this.onTogglePin,
    required this.onRenameConversation,
    required this.onDeleteConversation,
  });

  @override
  State<ChatHistoryDrawer> createState() => _ChatHistoryDrawerState();
}

class _ChatHistoryDrawerState extends State<ChatHistoryDrawer> {
  final _searchCtrl = TextEditingController();
  String _query = '';

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  List<Conversation> _filteredConversations() {
    final q = _query.trim().toLowerCase();
    final list = widget.conversations.where((c) {
      if (q.isEmpty) return true;
      if (c.title.toLowerCase().contains(q)) return true;
      if ((c.model ?? '').toLowerCase().contains(q)) return true;
      for (final m in c.messages) {
        if (m.content.toLowerCase().contains(q)) return true;
      }
      return false;
    }).toList();
    list.sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
    return list;
  }

  Future<void> _showRenameDialog(Conversation conv) async {
    final result = await showDialog<String>(
      context: context,
      builder: (_) => _RenameConversationDialog(initialTitle: conv.title),
    );
    if (result != null && result.isNotEmpty) {
      widget.onRenameConversation(conv.id, result);
    }
  }

  void _exportMarkdown(Conversation conv) {
    final l10n = context.l10n;
    Clipboard.setData(ClipboardData(text: conv.toMarkdown()));
    Navigator.of(context).pop();
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(l10n.markdownCopied)),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    final filtered = _filteredConversations();

    final nowLocal = DateTime.now().toLocal();
    final today = DateTime(nowLocal.year, nowLocal.month, nowLocal.day);
    final yesterday = today.subtract(const Duration(days: 1));

    final pinned = <Conversation>[];
    final todayList = <Conversation>[];
    final yesterdayList = <Conversation>[];
    final earlierList = <Conversation>[];

    for (final c in filtered) {
      if (c.pinned) {
        pinned.add(c);
        continue;
      }
      final localDate = c.updatedAt.toLocal();
      final day = DateTime(localDate.year, localDate.month, localDate.day);
      if (day == today) {
        todayList.add(c);
      } else if (day == yesterday) {
        yesterdayList.add(c);
      } else {
        earlierList.add(c);
      }
    }

    return NavigationDrawer(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 16, 16, 12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Icon(Icons.forum_outlined, size: 20, color: scheme.primary),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text(
                      l10n.chatHistory,
                      style: Theme.of(context).textTheme.titleMedium?.copyWith(
                            fontWeight: FontWeight.w700,
                          ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              FilledButton.tonalIcon(
                style: FilledButton.styleFrom(
                  padding: const EdgeInsets.symmetric(vertical: 12),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(16),
                  ),
                ),
                onPressed: () {
                  Navigator.of(context).pop();
                  widget.onNewConversation();
                },
                icon: const Icon(Icons.add_comment_outlined, size: 18),
                label: Text(l10n.newChatTitle),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _searchCtrl,
                onChanged: (v) => setState(() => _query = v),
                decoration: InputDecoration(
                  hintText: l10n.searchConversationsHint,
                  prefixIcon: const Icon(Icons.search, size: 20),
                  suffixIcon: _query.isNotEmpty
                      ? IconButton(
                          icon: const Icon(Icons.close, size: 18),
                          onPressed: () {
                            _searchCtrl.clear();
                            setState(() => _query = '');
                          },
                        )
                      : null,
                  filled: true,
                  fillColor: scheme.surfaceContainerHighest,
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 10,
                  ),
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(28),
                    borderSide: BorderSide.none,
                  ),
                  enabledBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(28),
                    borderSide: BorderSide.none,
                  ),
                  focusedBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(28),
                    borderSide: BorderSide(color: scheme.primary, width: 1.4),
                  ),
                ),
              ),
            ],
          ),
        ),
        const Divider(height: 1, indent: 16, endIndent: 16),
        if (filtered.isEmpty)
          Padding(
            padding: const EdgeInsets.all(24),
            child: Text(
              l10n.noMatchingConversations,
              textAlign: TextAlign.center,
              style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13),
            ),
          )
        else ...[
          if (pinned.isNotEmpty) ...[
            _GroupHeader(label: l10n.groupPinned),
            for (final c in pinned) _buildTile(context, c),
          ],
          if (todayList.isNotEmpty) ...[
            _GroupHeader(label: l10n.groupToday),
            for (final c in todayList) _buildTile(context, c),
          ],
          if (yesterdayList.isNotEmpty) ...[
            _GroupHeader(label: l10n.groupYesterday),
            for (final c in yesterdayList) _buildTile(context, c),
          ],
          if (earlierList.isNotEmpty) ...[
            _GroupHeader(label: l10n.groupEarlier),
            for (final c in earlierList) _buildTile(context, c),
          ],
        ],
        const SizedBox(height: 16),
      ],
    );
  }

  Widget _buildTile(BuildContext context, Conversation conv) {
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    final active = conv.id == widget.activeConversationId;

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 2),
      child: Material(
        color: active ? scheme.secondaryContainer : Colors.transparent,
        borderRadius: BorderRadius.circular(28),
        child: InkWell(
          borderRadius: BorderRadius.circular(28),
          onTap: () {
            Navigator.of(context).pop();
            widget.onSelectConversation(conv.id);
          },
          child: Padding(
            padding: const EdgeInsets.fromLTRB(14, 10, 6, 10),
            child: Row(
              children: [
                Icon(
                  conv.pinned
                      ? Icons.push_pin
                      : (active
                          ? Icons.chat_bubble
                          : Icons.chat_bubble_outline),
                  size: 18,
                  color: active
                      ? scheme.onSecondaryContainer
                      : (conv.pinned
                          ? scheme.primary
                          : scheme.onSurfaceVariant),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        conv.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 13.5,
                          fontWeight: active ? FontWeight.w600 : FontWeight.w500,
                          color: active
                              ? scheme.onSecondaryContainer
                              : scheme.onSurface,
                        ),
                      ),
                      const SizedBox(height: 3),
                      Row(
                        children: [
                          Flexible(
                            child: Text(
                              l10n.convSubtitle(
                                conv.messages.length,
                                conv.estimatedTokens,
                              ),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 11,
                                color: active
                                    ? scheme.onSecondaryContainer
                                        .withValues(alpha: 0.8)
                                    : scheme.onSurfaceVariant,
                              ),
                            ),
                          ),
                          if (conv.model != null && conv.model!.isNotEmpty) ...[
                            const SizedBox(width: 6),
                            Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 6,
                                vertical: 1,
                              ),
                              decoration: BoxDecoration(
                                color: active
                                    ? scheme.surface.withValues(alpha: 0.55)
                                    : scheme.surfaceContainerHighest,
                                borderRadius: BorderRadius.circular(8),
                              ),
                              child: ConstrainedBox(
                                constraints: const BoxConstraints(maxWidth: 86),
                                child: Text(
                                  conv.model!,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    fontSize: 10,
                                    fontFamily: 'monospace',
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                              ),
                            ),
                          ],
                        ],
                      ),
                    ],
                  ),
                ),
                PopupMenuButton<_ConversationAction>(
                  icon: Icon(
                    Icons.more_vert,
                    size: 18,
                    color: active
                        ? scheme.onSecondaryContainer
                        : scheme.onSurfaceVariant,
                  ),
                  onSelected: (action) {
                    switch (action) {
                      case _ConversationAction.pin:
                        widget.onTogglePin(conv.id);
                        break;
                      case _ConversationAction.rename:
                        _showRenameDialog(conv);
                        break;
                      case _ConversationAction.exportMarkdown:
                        _exportMarkdown(conv);
                        break;
                      case _ConversationAction.delete:
                        widget.onDeleteConversation(conv.id);
                        break;
                    }
                  },
                  itemBuilder: (ctx) => [
                    PopupMenuItem(
                      value: _ConversationAction.pin,
                      child: Row(
                        children: [
                          Icon(
                            conv.pinned
                                ? Icons.push_pin_outlined
                                : Icons.push_pin,
                            size: 18,
                          ),
                          const SizedBox(width: 10),
                          Text(
                            conv.pinned ? l10n.unpinAction : l10n.pinAction,
                          ),
                        ],
                      ),
                    ),
                    PopupMenuItem(
                      value: _ConversationAction.rename,
                      child: Row(
                        children: [
                          const Icon(Icons.drive_file_rename_outline, size: 18),
                          const SizedBox(width: 10),
                          Text(l10n.renameAction),
                        ],
                      ),
                    ),
                    PopupMenuItem(
                      value: _ConversationAction.exportMarkdown,
                      child: Row(
                        children: [
                          const Icon(Icons.description_outlined, size: 18),
                          const SizedBox(width: 10),
                          Text(l10n.exportMarkdown),
                        ],
                      ),
                    ),
                    PopupMenuItem(
                      value: _ConversationAction.delete,
                      child: Row(
                        children: [
                          Icon(
                            Icons.delete_outline,
                            size: 18,
                            color: scheme.error,
                          ),
                          const SizedBox(width: 10),
                          Text(
                            l10n.delete,
                            style: TextStyle(color: scheme.error),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _GroupHeader extends StatelessWidget {
  final String label;

  const _GroupHeader({required this.label});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(24, 14, 16, 4),
      child: Text(
        label,
        style: Theme.of(context).textTheme.labelMedium?.copyWith(
              color: scheme.onSurfaceVariant,
              fontWeight: FontWeight.w600,
              letterSpacing: 0.3,
            ),
      ),
    );
  }
}

class _RenameConversationDialog extends StatefulWidget {
  final String initialTitle;

  const _RenameConversationDialog({required this.initialTitle});

  @override
  State<_RenameConversationDialog> createState() =>
      _RenameConversationDialogState();
}

class _RenameConversationDialogState extends State<_RenameConversationDialog> {
  late final TextEditingController _ctrl;

  @override
  void initState() {
    super.initState();
    _ctrl = TextEditingController(text: widget.initialTitle);
  }

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    return AlertDialog(
      title: Text(l10n.renameConversationTitle),
      content: TextField(
        controller: _ctrl,
        autofocus: true,
        decoration: InputDecoration(
          labelText: l10n.conversationTitleLabel,
        ),
        onSubmitted: (val) => Navigator.of(context).pop(val.trim()),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l10n.cancel),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(_ctrl.text.trim()),
          child: Text(l10n.save),
        ),
      ],
    );
  }
}
