import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import 'common_card.dart';
import 'md3_motion.dart';

/// MD3 dialog for passphrase-encrypted configuration export (`LLBAK1:...` / `.llbak`).
Future<void> showBackupExportDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  final passCtrl = TextEditingController();
  final confirmCtrl = TextEditingController();
  var obscure = true;
  var working = false;
  var savingFile = false;
  String? passError;
  String? confirmError;
  String? errorMsg;
  BackupExportResult? result;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [passCtrl, confirmCtrl],
      child: StatefulBuilder(
        builder: (ctx, setDialogState) {
          final cs = Theme.of(ctx).colorScheme;
          final tt = Theme.of(ctx).textTheme;

          Future<void> runExport() async {
            final p1 = passCtrl.text;
            final p2 = confirmCtrl.text;
            if (p1.trim().isEmpty || p1.length < 6) {
              setDialogState(() {
                passError = s.t(
                  '请设置至少 6 位非空备份口令',
                  'Passphrase must be at least 6 characters',
                );
                confirmError = null;
              });
              return;
            }
            if (p1 != p2) {
              setDialogState(() {
                passError = null;
                confirmError = s.t(
                  '两次输入的口令不一致',
                  'Passphrases do not match',
                );
              });
              return;
            }
            setDialogState(() {
              working = true;
              passError = null;
              confirmError = null;
              errorMsg = null;
            });
            try {
              final res = await controller.exportEncryptedBackup(
                passphrase: p1,
              );
              if (!ctx.mounted) return;
              passCtrl.clear();
              confirmCtrl.clear();
              setDialogState(() => result = res);
            } catch (e) {
              if (!ctx.mounted) return;
              setDialogState(() => errorMsg = e.toString());
            } finally {
              if (ctx.mounted) {
                setDialogState(() => working = false);
              }
            }
          }

          return AlertDialog(
            icon: const Icon(Icons.enhanced_encryption_outlined),
            title: Text(s.t('导出加密配置备份', 'Export Encrypted Backup')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 500),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      s.t(
                        '用口令加密导出房间、节点与规则，便于跨设备迁移。',
                        'Encrypts saved rooms, secrets, custom relays, and port rules with your passphrase for cross-device migration.',
                      ),
                      style: tt.bodySmall?.copyWith(
                        color: cs.onSurfaceVariant,
                        height: 1.45,
                      ),
                    ),
                    const SizedBox(height: 14),
                    if (result == null) ...[
                      TextField(
                        controller: passCtrl,
                        obscureText: obscure,
                        onChanged: (_) {
                          if (passError != null || errorMsg != null) {
                            setDialogState(() {
                              passError = null;
                              confirmError = null;
                              errorMsg = null;
                            });
                          }
                        },
                        decoration: InputDecoration(
                          labelText: s.t('备份口令', 'Backup Passphrase'),
                          hintText: s.t('至少 6 位', 'At least 6 characters'),
                          prefixIcon: const Icon(Icons.key_rounded, size: 19),
                          errorText: passError,
                          suffixIcon: IconButton(
                            tooltip: obscure
                                ? s.t('显示口令', 'Show')
                                : s.t('隐藏口令', 'Hide'),
                            onPressed: () =>
                                setDialogState(() => obscure = !obscure),
                            icon: Icon(
                              obscure
                                  ? Icons.visibility_outlined
                                  : Icons.visibility_off_outlined,
                              size: 19,
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(height: 10),
                      TextField(
                        controller: confirmCtrl,
                        obscureText: obscure,
                        onChanged: (_) {
                          if (confirmError != null || errorMsg != null) {
                            setDialogState(() {
                              confirmError = null;
                              errorMsg = null;
                            });
                          }
                        },
                        decoration: InputDecoration(
                          labelText: s.t('再次确认口令', 'Confirm Passphrase'),
                          prefixIcon: const Icon(
                            Icons.verified_user_outlined,
                            size: 19,
                          ),
                          errorText: confirmError,
                        ),
                      ),
                    ] else ...[
                      Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(12),
                        decoration: BoxDecoration(
                          color: cs.primaryContainer.withValues(alpha: 0.45),
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Wrap(
                              spacing: 6,
                              runSpacing: 6,
                              children: [
                                TonalBadge(
                                  icon: Icons.meeting_room_outlined,
                                  label: s.t(
                                    '房间 ${result!.roomsCount}',
                                    'Rooms ${result!.roomsCount}',
                                  ),
                                ),
                                TonalBadge(
                                  icon: Icons.hub_outlined,
                                  label: s.t(
                                    '自定义节点 ${result!.customRelaysCount}',
                                    'Relays ${result!.customRelaysCount}',
                                  ),
                                ),
                                TonalBadge(
                                  icon: Icons.alt_route_rounded,
                                  label: s.t(
                                    '端口规则 ${result!.portForwardsCount}',
                                    'Forwards ${result!.portForwardsCount}',
                                  ),
                                ),
                              ],
                            ),
                            const SizedBox(height: 10),
                            Container(
                              width: double.infinity,
                              padding: const EdgeInsets.all(10),
                              decoration: BoxDecoration(
                                color: cs.surface,
                                borderRadius: BorderRadius.circular(8),
                                border: Border.all(
                                  color: cs.outlineVariant
                                      .withValues(alpha: 0.5),
                                ),
                              ),
                              child: SelectableText(
                                result!.blob.length > 180
                                    ? '${result!.blob.substring(0, 180)}…'
                                    : result!.blob,
                                style: const TextStyle(
                                  fontFamily: kLanLinkMonoFontFamily,
                                  fontFamilyFallback: kLanLinkMonoFontFallback,
                                  fontSize: 11.5,
                                  height: 1.4,
                                ),
                              ),
                            ),
                            const SizedBox(height: 10),
                            Wrap(
                              spacing: 8,
                              runSpacing: 8,
                              children: [
                                FilledButton.icon(
                                  onPressed: () async {
                                    await Clipboard.setData(
                                      ClipboardData(text: result!.blob),
                                    );
                                    if (ctx.mounted) {
                                      ctx.showToast(
                                        s.t(
                                          '已复制加密备份密文',
                                          'Encrypted backup copied',
                                        ),
                                      );
                                    }
                                  },
                                  icon: const Icon(
                                    Icons.copy_rounded,
                                    size: 16,
                                  ),
                                  label: Text(
                                    s.t('复制密文', 'Copy Backup Text'),
                                  ),
                                ),
                                OutlinedButton.icon(
                                  onPressed: savingFile
                                      ? null
                                      : () async {
                                          setDialogState(
                                            () => savingFile = true,
                                          );
                                          try {
                                            final saved = await controller
                                                .saveEncryptedBackupFile(
                                              result!,
                                            );
                                            if (ctx.mounted) {
                                              final name = saved
                                                  .split(Platform.pathSeparator)
                                                  .last;
                                              ctx.showToast(
                                                Platform.isAndroid
                                                    ? s.t(
                                                        '已调用系统分享：$name',
                                                        'Shared $name',
                                                      )
                                                    : s.t(
                                                        '已保存备份文件：$name',
                                                        'Saved backup: $name',
                                                      ),
                                              );
                                            }
                                          } catch (e) {
                                            if (ctx.mounted) {
                                              ctx.showToast(e.toString());
                                            }
                                          } finally {
                                            if (ctx.mounted) {
                                              setDialogState(
                                                () => savingFile = false,
                                              );
                                            }
                                          }
                                        },
                                  icon: savingFile
                                      ? const SizedBox(
                                          width: 14,
                                          height: 14,
                                          child: CircularProgressIndicator(
                                            strokeWidth: 2,
                                          ),
                                        )
                                      : Icon(
                                          Platform.isAndroid
                                              ? Icons.share_rounded
                                              : Icons.save_alt_rounded,
                                          size: 16,
                                        ),
                                  label: Text(
                                    Platform.isAndroid
                                        ? s.t('分享发送', 'Share')
                                        : s.t('保存 .llbak 文件', 'Save .llbak'),
                                  ),
                                ),
                              ],
                            ),
                          ],
                        ),
                      ),
                    ],
                    if (errorMsg != null) ...[
                      const SizedBox(height: 10),
                      Text(
                        errorMsg!,
                        style: TextStyle(color: cs.error, fontSize: 12.5),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            actions: [
              if (result == null) ...[
                TextButton(
                  onPressed: () => Navigator.pop(ctx),
                  child: Text(s.t('取消', 'Cancel')),
                ),
                FilledButton.icon(
                  onPressed: working ? null : runExport,
                  icon: working
                      ? const SizedBox(
                          width: 14,
                          height: 14,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.lock_outline_rounded, size: 17),
                  label: Text(s.t('加密导出', 'Encrypt & Export')),
                ),
              ] else
                FilledButton(
                  onPressed: () => Navigator.pop(ctx),
                  child: Text(s.t('完成', 'Done')),
                ),
            ],
          );
        },
      ),
    ),
  );
}

/// MD3 dialog for decrypting and restoring a `LLBAK1:...` or `.llbak` backup.
Future<void> showBackupImportDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  String expandHomePath(String raw) {
    if (Platform.isWindows || !raw.startsWith('~/')) return raw;
    final home = Platform.environment['HOME'];
    if (home == null || home.isEmpty) return raw;
    return '$home/${raw.substring(2)}';
  }

  final blobCtrl = TextEditingController();
  final passCtrl = TextEditingController();
  final filePathCtrl = TextEditingController();
  final recentFilesFuture = controller.listRecentBackupFiles();
  var obscure = true;
  var mode = 'merge'; // 'merge' | 'replace'
  var applySettings = false;
  var working = false;
  var loadingFile = false;
  var loadSeq = 0;
  String? loadedFromPath;
  String? errorMsg;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [blobCtrl, passCtrl, filePathCtrl],
      child: StatefulBuilder(
        builder: (ctx, setDialogState) {
          final cs = Theme.of(ctx).colorScheme;
          final tt = Theme.of(ctx).textTheme;

          Future<bool> loadFile(String path) async {
            final rawClean = path.trim().replaceAll('"', '');
            if (rawClean.isEmpty) return false;
            final clean = expandHomePath(rawClean);
            final mySeq = ++loadSeq;
            // Clear any previously loaded backup blob immediately so a failed file switch
            // can never silently import the previous file's ciphertext.
            setDialogState(() {
              loadingFile = true;
              loadedFromPath = null;
              blobCtrl.clear();
              errorMsg = null;
            });
            try {
              final f = File(clean);
              if (!await f.exists()) {
                if (!ctx.mounted || mySeq != loadSeq) return false;
                setDialogState(() {
                  loadingFile = false;
                  errorMsg = s.t('找不到指定备份文件', 'Backup file not found');
                });
                return false;
              }
              if (await f.length() > 256 * 1024) {
                if (!ctx.mounted || mySeq != loadSeq) return false;
                setDialogState(() {
                  loadingFile = false;
                  errorMsg = s.t(
                    '备份文件超过 256 KB 上限，请确认选择了正确的 .llbak 文件',
                    'Backup file exceeds 256 KB limit',
                  );
                });
                return false;
              }
              final content = await f.readAsString();
              if (!ctx.mounted || mySeq != loadSeq) return false;
              setDialogState(() {
                loadingFile = false;
                loadedFromPath = clean;
                blobCtrl.text = content.trim();
                errorMsg = null;
              });
              ctx.showToast(
                s.t(
                  '已载入备份文件：${clean.split(Platform.pathSeparator).last}',
                  'Loaded backup file',
                ),
              );
              return true;
            } catch (e) {
              if (!ctx.mounted || mySeq != loadSeq) return false;
              setDialogState(() {
                loadingFile = false;
                errorMsg = e.toString();
              });
              return false;
            }
          }

          Future<void> runImport() async {
            if (working || loadingFile) return;
            setDialogState(() {
              working = true;
              errorMsg = null;
            });
            var popped = false;
            try {
              final cleanPath = expandHomePath(
                filePathCtrl.text.trim().replaceAll('"', ''),
              );
              var rawBlob = blobCtrl.text.trim();
              // If the user typed a different file path after loading an earlier file, reload
              // from the newly entered path instead of silently importing stale ciphertext.
              if (cleanPath.isNotEmpty &&
                  (rawBlob.isEmpty ||
                      (loadedFromPath != null &&
                          loadedFromPath != cleanPath))) {
                final loaded = await loadFile(cleanPath);
                if (!ctx.mounted) return;
                if (!loaded) return;
                rawBlob = blobCtrl.text.trim();
              }
              if (rawBlob.isEmpty) {
                setDialogState(
                  () => errorMsg = s.t(
                    '请先粘贴 LLBAK1:... 加密备份内容或载入 .llbak 文件',
                    'Paste LLBAK1:... backup text or load a .llbak file',
                  ),
                );
                return;
              }
              if (passCtrl.text.trim().isEmpty || passCtrl.text.length < 6) {
                setDialogState(
                  () => errorMsg = s.t(
                    '请输入至少 6 位备份解密口令',
                    'Enter backup passphrase (at least 6 chars)',
                  ),
                );
                return;
              }
              if (mode == 'replace') {
                final confirmed = await showMd3ConfirmDeleteDialog(
                  context: ctx,
                  icon: Icons.sync_problem_rounded,
                  title: s.t(
                    '确认覆盖现有配置？',
                    'Replace Existing Configuration?',
                  ),
                  message: s.t(
                    '覆盖模式将替换当前设备的房间、节点、规则及偏好（系统开机自启保留，但自动连接房间需重新勾选；若当前正在联机请先断开）。确定继续吗？',
                    'Replace mode overwrites saved rooms, custom relays, port forwards, and portable preferences (OS boot startup stays intact, but auto-start room selections are cleared; disconnect active rooms first). Continue?',
                  ),
                  confirmLabel: s.t('确认覆盖', 'Replace'),
                  cancelLabel: s.t('取消', 'Cancel'),
                );
                if (!confirmed || !ctx.mounted) return;
              }
              final res = await controller.importEncryptedBackup(
                passphrase: passCtrl.text,
                blob: rawBlob,
                mode: mode,
                applySettings: mode == 'replace' || applySettings,
              );
              if (!ctx.mounted) return;
              passCtrl.clear();
              Navigator.pop(ctx);
              popped = true;
              if (context.mounted) {
                context.showToast(
                  s.t(
                    '已恢复：房间 ${res.importedRooms}、节点 ${res.importedRelays}、规则 ${res.importedForwards}${res.skippedRooms > 0 ? "，跳过 ${res.skippedRooms} 个重复" : ""}',
                    'Restored: ${res.importedRooms} rooms, ${res.importedRelays} relays, ${res.importedForwards} forwards${res.skippedRooms > 0 ? ", ${res.skippedRooms} duplicates skipped" : ""}',
                  ),
                );
              }
            } catch (e) {
              if (ctx.mounted) {
                setDialogState(() => errorMsg = e.toString());
              }
            } finally {
              if (!popped) {
                if (ctx.mounted) {
                  setDialogState(() => working = false);
                } else {
                  working = false;
                }
              }
            }
          }

          return AlertDialog(
            icon: const Icon(Icons.restore_rounded),
            title: Text(s.t('导入加密配置备份', 'Import Encrypted Backup')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 540),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (!Platform.isAndroid) ...[
                      FutureBuilder<List<File>>(
                        future: recentFilesFuture,
                        builder: (fbCtx, snap) {
                          final files = snap.data ?? const [];
                          if (files.isEmpty) return const SizedBox.shrink();
                          return Padding(
                            padding: const EdgeInsets.only(bottom: 10),
                            child: Wrap(
                              spacing: 6,
                              runSpacing: 6,
                              children: files.map((f) {
                                final name =
                                    f.path.split(Platform.pathSeparator).last;
                                return ActionChip(
                                  visualDensity: VisualDensity.compact,
                                  avatar: const Icon(
                                    Icons.description_outlined,
                                    size: 15,
                                  ),
                                  label: Text(
                                    name,
                                    style: const TextStyle(fontSize: 11.5),
                                  ),
                                  onPressed: () {
                                    filePathCtrl.text = f.path;
                                    loadFile(f.path);
                                  },
                                );
                              }).toList(),
                            ),
                          );
                        },
                      ),
                      Row(
                        children: [
                          Expanded(
                            child: TextField(
                              controller: filePathCtrl,
                              onChanged: (v) {
                                final clean = expandHomePath(
                                  v.trim().replaceAll('"', ''),
                                );
                                if (loadingFile ||
                                    (loadedFromPath != null &&
                                        loadedFromPath != clean)) {
                                  loadSeq++;
                                  setDialogState(() {
                                    loadingFile = false;
                                    loadedFromPath = null;
                                    blobCtrl.clear();
                                    errorMsg = null;
                                  });
                                }
                              },
                              decoration: InputDecoration(
                                isDense: true,
                                labelText: s.t(
                                  '本地 .llbak 文件路径（可选）',
                                  'Local .llbak file path (optional)',
                                ),
                                hintText: r'C:\Users\...\LanLink-backup.llbak',
                              ),
                            ),
                          ),
                          const SizedBox(width: 8),
                          OutlinedButton(
                            onPressed: (working || loadingFile)
                                ? null
                                : () => loadFile(filePathCtrl.text),
                            child: Text(s.t('载入文件', 'Load File')),
                          ),
                        ],
                      ),
                      const SizedBox(height: 10),
                    ],
                    TextField(
                      controller: blobCtrl,
                      maxLines: 3,
                      onChanged: (_) {
                        // Invalidate any in-flight file read when user manually edits ciphertext.
                        loadSeq++;
                        setDialogState(() {
                          loadingFile = false;
                          loadedFromPath = null;
                          if (errorMsg != null) errorMsg = null;
                        });
                      },
                      decoration: InputDecoration(
                        labelText: s.t(
                          '备份密文',
                          'Encrypted Backup Text',
                        ),
                        hintText: 'LLBAK1:...',
                        suffixIcon: IconButton(
                          tooltip: s.t('从剪贴板粘贴', 'Paste from Clipboard'),
                          onPressed: () async {
                            final data = await Clipboard.getData(
                              Clipboard.kTextPlain,
                            );
                            final text = data?.text?.trim() ?? '';
                            if (text.isNotEmpty && ctx.mounted) {
                              loadSeq++;
                              setDialogState(() {
                                loadingFile = false;
                                loadedFromPath = null;
                                blobCtrl.text = text;
                                errorMsg = null;
                              });
                            }
                          },
                          icon: const Icon(
                            Icons.content_paste_rounded,
                            size: 19,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 10),
                    TextField(
                      controller: passCtrl,
                      obscureText: obscure,
                      onChanged: (_) {
                        if (errorMsg != null) {
                          setDialogState(() => errorMsg = null);
                        }
                      },
                      decoration: InputDecoration(
                        labelText: s.t('备份解密口令', 'Decryption Passphrase'),
                        prefixIcon: const Icon(Icons.key_rounded, size: 19),
                        suffixIcon: IconButton(
                          onPressed: () =>
                              setDialogState(() => obscure = !obscure),
                          icon: Icon(
                            obscure
                                ? Icons.visibility_outlined
                                : Icons.visibility_off_outlined,
                            size: 19,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),
                    SegmentedButton<String>(
                      showSelectedIcon: false,
                      segments: [
                        ButtonSegment(
                          value: 'merge',
                          label: Text(s.t('合并导入', 'Merge')),
                        ),
                        ButtonSegment(
                          value: 'replace',
                          label: Text(s.t('覆盖替换', 'Replace All')),
                        ),
                      ],
                      selected: {mode},
                      onSelectionChanged: (v) =>
                          setDialogState(() => mode = v.first),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      mode == 'merge'
                          ? s.t(
                              '保留现有房间与节点，自动跳过重复项。',
                              'Keeps existing rooms & relays, deduplicating matching entries.',
                            )
                          : s.t(
                              '替换当前设备的房间、节点、规则与偏好，不影响开机自启。',
                              'Replaces saved rooms, custom relays, forwards & portable preferences (keeps local boot settings).',
                            ),
                      style: tt.bodySmall?.copyWith(
                        color: cs.onSurfaceVariant,
                        height: 1.4,
                      ),
                    ),
                    if (mode == 'merge')
                      Padding(
                        padding: const EdgeInsets.only(top: 4),
                        child: CheckboxListTile(
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(10),
                          ),
                          contentPadding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 2,
                          ),
                          dense: true,
                          controlAffinity: ListTileControlAffinity.leading,
                          value: applySettings,
                          onChanged: (v) =>
                              setDialogState(() => applySettings = v ?? false),
                          title: Text(
                            s.t(
                              '同时同步外观主题、昵称与模式偏好',
                              'Also restore theme, nickname & Pro mode preferences',
                            ),
                            style: tt.bodySmall,
                          ),
                        ),
                      ),
                    if (errorMsg != null) ...[
                      const SizedBox(height: 8),
                      Text(
                        errorMsg!,
                        style: TextStyle(color: cs.error, fontSize: 12.5),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: working ? null : () => Navigator.pop(ctx),
                child: Text(s.t('取消', 'Cancel')),
              ),
              FilledButton.icon(
                onPressed: (working || loadingFile) ? null : runImport,
                icon: working
                    ? const SizedBox(
                        width: 14,
                        height: 14,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.download_done_rounded, size: 17),
                label: Text(s.t('解密并导入', 'Decrypt & Import')),
              ),
            ],
          );
        },
      ),
    ),
  );
}
