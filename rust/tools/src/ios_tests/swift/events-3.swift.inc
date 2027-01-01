
    private func updateComputerNotifications(_ data: [String: Any]?, address: String) {
        guard let data else { computerNotifications[address]?.isHidden = true; return }
        computerSnapshots[address] = data
        let rows = ComputerNotificationSummary.clients(data)
        computerNotifications[address]?.text = rows.map { String(describing: $0["unread"] ?? 0) }.joined(separator: ",")
        computerNotifications[address]?.isHidden = rows.isEmpty
    }
