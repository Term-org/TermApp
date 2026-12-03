package app.term.one.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.util.TypedValue
import android.view.Gravity
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import app.term.one.R

class BootstrapView(context: Context) : LinearLayout(context) {

    var onRetry: (() -> Unit)? = null
    var onSkip: (() -> Unit)? = null

    private val dp = resources.displayMetrics.density
    private val statusView = TextView(context)
    private val bar = ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal)
    private val logScroll = ScrollView(context)
    private val logView = TextView(context)
    private val buttons = LinearLayout(context)
    private val hintView = TextView(context)
    private val copyButton: TextView
    private var copyText = ""

    init {
        orientation = VERTICAL
        gravity = Gravity.CENTER
        setBackgroundColor(Color.BLACK)
        isClickable = true
        isFocusable = true
        val pad = (28 * dp).toInt()
        setPadding(pad, pad, pad, pad)

        val title = TextView(context).apply {
            text = "Setting up ${context.getString(R.string.app_name)}"
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            gravity = Gravity.CENTER
        }
        addView(title, LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))

        val subtitle = TextView(context).apply {
            text = "Installing the base system (bash, coreutils, curl, wget and more). This needs internet and only happens once."
            setTextColor(Color.parseColor("#94A3B8"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            gravity = Gravity.CENTER
        }
        addView(
            subtitle,
            LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
                topMargin = (8 * dp).toInt()
            }
        )

        bar.max = 100
        bar.progressTintList = ColorStateList.valueOf(Color.parseColor("#38BDF8"))
        addView(
            bar,
            LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
                topMargin = (24 * dp).toInt()
            }
        )

        statusView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        statusView.gravity = Gravity.CENTER
        addView(
            statusView,
            LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
                topMargin = (12 * dp).toInt()
            }
        )

        // The log of a failed setup. It can be scrolled and selected, and copied with a button.
        logView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
        logView.typeface = Typeface.MONOSPACE
        logView.setTextColor(Color.parseColor("#94A3B8"))
        logView.setTextIsSelectable(true)
        val inner = (10 * dp).toInt()
        logView.setPadding(inner, inner, inner, inner)
        logScroll.addView(logView)
        logScroll.background = GradientDrawable().apply {
            cornerRadius = 8 * dp
            setColor(Color.parseColor("#0F172A"))
        }
        logScroll.visibility = GONE
        addView(
            logScroll,
            LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, (220 * dp).toInt()).apply {
                topMargin = (16 * dp).toInt()
            }
        )

        buttons.orientation = VERTICAL
        buttons.gravity = Gravity.CENTER_HORIZONTAL
        buttons.visibility = GONE
        val row = LinearLayout(context).apply {
            orientation = HORIZONTAL
            gravity = Gravity.CENTER
        }
        copyButton = makeButton("Copy log", "#334155") { copyLog() }
        row.addView(makeButton("Retry", "#2563EB") { onRetry?.invoke() }, buttonParams())
        row.addView(copyButton, buttonParams())
        buttons.addView(row, LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        // Android's own shell is the last resort, so it is the quietest button.
        buttons.addView(
            makeButton("Use system shell", "#1E293B") { onSkip?.invoke() },
            buttonParams().apply { topMargin = (12 * dp).toInt() }
        )
        addView(
            buttons,
            LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
                topMargin = (20 * dp).toInt()
            }
        )

        hintView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        hintView.setTextColor(Color.parseColor("#64748B"))
        hintView.gravity = Gravity.CENTER
        hintView.visibility = GONE
        addView(
            hintView,
            LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
                topMargin = (12 * dp).toInt()
            }
        )
    }

    fun showProgress(stage: String, percent: Int) {
        buttons.visibility = GONE
        logScroll.visibility = GONE
        hintView.visibility = GONE
        bar.visibility = VISIBLE
        statusView.setTextColor(Color.parseColor("#E2E8F0"))
        if (percent < 0) {
            bar.isIndeterminate = true
            statusView.text = "$stage..."
        } else {
            bar.isIndeterminate = false
            bar.progress = percent
            statusView.text = "$stage... $percent%"
        }
    }

    fun showError(message: String) {
        showFailure(message, "")
    }

    fun showFailure(message: String, report: String) {
        bar.visibility = GONE
        statusView.setTextColor(Color.parseColor("#F87171"))
        statusView.text = "Setup failed: $message"
        copyText = "Setup failed: $message\n\n$report"
        copyButton.visibility = if (report.isEmpty()) GONE else VISIBLE
        if (report.isNotEmpty()) {
            logView.text = report
            logScroll.visibility = VISIBLE
            logScroll.post { logScroll.fullScroll(FOCUS_DOWN) }
        } else {
            logScroll.visibility = GONE
        }
        hintView.text = "The system shell opens Android's own shell, without the base system. Use it only when you need it."
        hintView.visibility = VISIBLE
        buttons.visibility = VISIBLE
    }

    private fun copyLog() {
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboard.setPrimaryClip(ClipData.newPlainText("Setup log", copyText))
        hintView.text = "The log was copied."
    }

    private fun buttonParams(): LayoutParams =
        LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, (44 * dp).toInt()).apply {
            val m = (4 * dp).toInt()
            setMargins(m, 0, m, 0)
        }

    private fun makeButton(label: String, background: String, onClick: () -> Unit): TextView =
        TextView(context).apply {
            text = label
            gravity = Gravity.CENTER
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setTextColor(Color.WHITE)
            val pad = (16 * dp).toInt()
            setPadding(pad, 0, pad, 0)
            this.background = GradientDrawable().apply {
                cornerRadius = 8 * dp
                setColor(Color.parseColor(background))
            }
            isClickable = true
            setOnClickListener { onClick() }
        }
}