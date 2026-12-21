// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

/// IINA-style cross-platform Plugin Manager view for Ferrite (100% free & open-source).
public struct PluginsManagerView: View {
    @Bindable public var viewModel: AppViewModel
    @State private var showInstallSheet = false
    @State private var manifestDraft = """
{
  "identifier": "org.example.custom-plugin",
  "name": "My Custom Plugin",
  "version": "1.0.0",
  "author": "Community",
  "description": "Custom OSD / webhook plugin compatible with Ferrite & IINA Info.json.",
  "permissions": ["osd", "menu"],
  "events": ["file-loaded"],
  "menuItems": [{"id": "ping", "title": "Show OSD Message", "actionType": "osd", "actionTarget": "Hello from custom plugin!"}]
}
"""
    @State private var lastEffect: String?

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        NavigationStack {
            List {
                if let lastEffect {
                    Section {
                        Label(lastEffect, systemImage: "sparkles")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }

                Section("Installed Plugins (IINA-Style Manifests)") {
                    ForEach(viewModel.universal.plugins) { plugin in
                        VStack(alignment: .leading, spacing: 6) {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 6) {
                                        Text(plugin.name).font(.headline)
                                        Text("v\(plugin.version)")
                                            .font(.caption2.monospaced())
                                            .foregroundStyle(.secondary)
                                        if plugin.isBuiltin {
                                            Text("BUILT-IN")
                                                .font(.system(size: 9, weight: .bold))
                                                .padding(.horizontal, 5)
                                                .padding(.vertical, 2)
                                                .background(Color.accentColor.opacity(0.2), in: Capsule())
                                        }
                                    }
                                    Text(plugin.author)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                                Toggle("", isOn: Binding(
                                    get: { plugin.enabled },
                                    set: { newVal in
                                        viewModel.catalog?.setPluginEnabled(identifier: plugin.identifier, enabled: newVal)
                                        viewModel.universal.reloadAll(catalog: viewModel.catalog)
                                    }
                                ))
                                .labelsHidden()
                            }

                            Text(plugin.description)
                                .font(.caption)
                                .foregroundStyle(.secondary)

                            HStack(spacing: 4) {
                                ForEach(plugin.permissions, id: \.self) { perm in
                                    Text(perm)
                                        .font(.system(size: 10, weight: .medium))
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 2)
                                        .background(Color.secondary.opacity(0.15), in: RoundedRectangle(cornerRadius: 4))
                                }
                            }

                            if plugin.enabled, !plugin.menuItems.isEmpty {
                                HStack(spacing: 8) {
                                    ForEach(plugin.menuItems) { item in
                                        Button(item.title) {
                                            if let eff = try? viewModel.catalog?.triggerPlugin(identifier: plugin.identifier, actionId: item.id) {
                                                lastEffect = "\(plugin.name): \(eff.message)"
                                            }
                                        }
                                        .buttonStyle(.bordered)
                                        .ferriteSmallControl()
                                    }
                                }
                                .padding(.top, 2)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                }
            }
            .navigationTitle("Plugins")
            .toolbar {
                ToolbarItem(placement: .automatic) {
                    Button {
                        showInstallSheet = true
                    } label: {
                        Label("Install Plugin", systemImage: "plus")
                    }
                }
            }
            .sheet(isPresented: $showInstallSheet) {
                NavigationStack {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("Paste an IINA-compatible Info.json manifest to install a cross-platform Ferrite plugin:")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                        #if os(tvOS)
                        TextField("Info.json manifest", text: $manifestDraft)
                        #else
                        TextEditor(text: $manifestDraft)
                            .font(.system(.caption, design: .monospaced))
                            .frame(minHeight: 220)
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color.secondary.opacity(0.3)))
                        #endif
                        Spacer()
                    }
                    .padding()
                    .navigationTitle("Install .ferriteplugin")
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel") { showInstallSheet = false }
                        }
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Install") {
                                if (try? viewModel.catalog?.installPlugin(manifestJSON: manifestDraft)) != nil {
                                    viewModel.universal.reloadAll(catalog: viewModel.catalog)
                                    showInstallSheet = false
                                }
                            }
                        }
                    }
                }
                .frame(minWidth: 460, minHeight: 360)
            }
        }
    }
}
