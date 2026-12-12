//! Initial curriculum seed: WGU B.S. Computer Science (59/119 CUs, 18 courses)
//! and all 14 D286 Java Fundamentals Chapter 20 labs with exact zyBooks test cases.

use crate::store::{ItemFile, Store, TestCaseSpec, UpsertCardInput, UpsertItemInput};

pub fn seed_if_empty(store: &Store) -> Result<(), String> {
    if !store.is_empty()? {
        return Ok(());
    }

    let track = store.upsert_track(
        "wgu-bscs",
        "WGU B.S. Computer Science",
        "Prior BSCS catalog (119 CUs)",
        "Finish degree by May 20, 2027",
        "2027-05-20",
        59,
        119,
        "CUs",
        1,
    )?;

    let courses: &[(&str, &str, &str, i64, &str, &str)] = &[
        (
            "D286",
            "Java Fundamentals",
            "coding",
            3,
            "active",
            "OA mirrors Ch. 20 (14 coding labs): Scanner, control flow, arrays, static methods, OOP, inheritance, ArrayList.",
        ),
        (
            "C959",
            "Discrete Mathematics I",
            "math",
            4,
            "active",
            "OA — logic, proofs, sets, functions, algorithms, number theory; unblocks C960.",
        ),
        (
            "D287",
            "Java Frameworks",
            "pa",
            3,
            "active",
            "PA — Spring Boot / Thymeleaf inventory web app in GitLab.",
        ),
        (
            "D288",
            "Back-End Programming",
            "pa",
            3,
            "active",
            "PA — Spring Boot REST + JPA + MySQL travel backend; start while D287 grades.",
        ),
        (
            "D387",
            "Advanced Java",
            "pa",
            3,
            "queued",
            "PA — multithreading, i18n, time zones, Docker; close Java/Spring while warm.",
        ),
        (
            "D281",
            "Linux Foundations",
            "oa",
            3,
            "queued",
            "OA — LPI Linux Essentials; fast OA while D387 grades.",
        ),
        (
            "C960",
            "Discrete Mathematics II",
            "math",
            4,
            "queued",
            "OA — algorithms, number theory, recursion, counting, probability; unblocks C950.",
        ),
        (
            "C949",
            "Data Structures & Algorithms I",
            "coding",
            4,
            "queued",
            "OA — Big-O, lists, stacks, queues, trees, heaps, hash tables, sorting, graphs.",
        ),
        (
            "C950",
            "Data Structures & Algorithms II",
            "pa",
            4,
            "queued",
            "PA — WGUPS parcel routing in Python (custom hash table + delivery algorithm).",
        ),
        (
            "C458",
            "Health, Fitness, and Wellness",
            "oa",
            4,
            "queued",
            "OA — fast OA while C950 grades.",
        ),
        (
            "D284",
            "Software Engineering",
            "pa",
            4,
            "queued",
            "PA — software engineering proposal rubric paper.",
        ),
        (
            "D686",
            "Operating Systems for Computer Scientists",
            "oa",
            3,
            "queued",
            "OA — processes, scheduling, concurrency, memory, filesystems.",
        ),
        (
            "D480",
            "Software Design & Quality Assurance",
            "pa",
            3,
            "queued",
            "PA — design & QA rubric paper.",
        ),
        (
            "D429",
            "Intro to AI for Computer Scientists",
            "oa",
            2,
            "queued",
            "OA — search, heuristics, ML fundamentals; unblocks D682.",
        ),
        (
            "D682",
            "AI Optimization for Computer Scientists",
            "pa",
            3,
            "queued",
            "PA — ML optimization project; unblocks D683.",
        ),
        (
            "D336",
            "Business of IT - Applications (ITIL 4)",
            "oa",
            4,
            "queued",
            "OA — ITIL 4 Foundation; fast OA while D682 grades.",
        ),
        (
            "D683",
            "Advanced AI and ML",
            "pa",
            3,
            "queued",
            "PA — builds project extended in D687 Capstone.",
        ),
        (
            "D687",
            "CS Project Development with a Team (Capstone)",
            "pa",
            3,
            "queued",
            "PA — Capstone expanding D683 + peer review.",
        ),
    ];

    let mut d286_id = 0;
    for (idx, (code, title, kind, credits, status, summary)) in courses.iter().enumerate() {
        let c = store.upsert_course(
            track.id,
            code,
            title,
            kind,
            *credits,
            status,
            (idx + 1) as i64,
            summary,
            "",
            "",
        )?;
        if *code == "D286" {
            d286_id = c.id;
        }
    }

    let skills: &[(&str, i64, &str)] = &[
        ("Scanner & String parsing", 1, "current focus"),
        ("Control flow & arrays", 0, "pending"),
        ("Static methods & Random", 0, "pending"),
        ("Classes, encapsulation & helpers", 0, "pending"),
        ("Constructors & overloading", 0, "pending"),
        ("Inheritance & ArrayList<T>", 0, "pending"),
    ];
    for (idx, (name, level, note)) in skills.iter().enumerate() {
        store.upsert_skill(d286_id, name, *level, note, (idx + 1) as i64)?;
    }

    for (idx, lab) in d286_labs().into_iter().enumerate() {
        let mut item = lab;
        item.sort_order = Some((idx + 1) as i64);
        store.upsert_item(&item)?;
    }

    store.set_kv("active_track", "wgu-bscs")?;
    store.set_kv("active_course", "D286")?;
    store.set_kv("active_item", "lab04")?;
    store.set_kv(
        "coach_note",
        "Start with 20.4 (Name, Age, Salary). Watch two traps: 'Pat Ford' has a space, and '60,000' has a comma. Hit Ctrl+Enter to compile and run OpenJDK 21 tests live.",
    )?;
    Ok(())
}

fn f(name: &str, editable: bool, content: &str) -> ItemFile {
    ItemFile {
        name: name.to_string(),
        editable,
        content: content.to_string(),
    }
}

fn tc(name: &str, input: &str, expected: &str) -> TestCaseSpec {
    TestCaseSpec {
        name: name.to_string(),
        input: input.to_string(),
        expected: expected.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn lab(
    slug: &str,
    num: &str,
    short: &str,
    title: &str,
    skill: &str,
    prompt: &str,
    main_class: &str,
    files: Vec<ItemFile>,
    tests: Vec<TestCaseSpec>,
) -> UpsertItemInput {
    UpsertItemInput {
        track_slug: Some("wgu-bscs".into()),
        course_code: "D286".into(),
        slug: slug.into(),
        num: Some(num.into()),
        short_label: Some(short.into()),
        title: title.into(),
        kind: "code".into(),
        language: Some("java".into()),
        skill: Some(skill.into()),
        prompt_md: prompt.into(),
        main_class: Some(main_class.into()),
        files: Some(files),
        tests: Some(tests),
        rubric: None,
        meta: None,
        sort_order: None,
    }
}

fn d286_labs() -> Vec<UpsertItemInput> {
    vec![
        lab(
            "lab01",
            "20.1",
            "1 Print",
            "20.1 Practice Lab 1 — ASCII Pattern",
            "Control flow & arrays",
            "Write a program that outputs the pattern shown below, ending with a newline. Each line of the pattern contains 5 characters including whitespace.\n\nThe output is:\n\nH   H\nH   H\nHHHHH\nH   H\nH   H",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "public class LabProgram {\n   public static void main(String[] args) {\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![tc(
                "Exact H pattern",
                "",
                "H   H\nH   H\nHHHHH\nH   H\nH   H\n",
            )],
        ),
        lab(
            "lab02",
            "20.2",
            "2 Mult",
            "20.2 Practice Lab 2 — Repeated Multiplication",
            "Scanner & String parsing",
            "Write a program that collects two integer inputs and assigns them to the variables starting_num and multiplier. Multiply starting_num by multiplier and output the result. Repeat this process two more times, each time multiplying the previous result by multiplier. The three product outputs should be separated by a whitespace character, ending with a newline.",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\npublic class LabProgram {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![
                tc("2 and 5", "2\n5\n", "10 50 250\n"),
                tc("3 and 2", "3\n2\n", "6 12 24\n"),
            ],
        ),
        lab(
            "lab03",
            "20.3",
            "3 Div",
            "20.3 Practice Lab 3 — Wedding Tables (Int Division)",
            "Scanner & String parsing",
            "Write a program that calculates the number of full tables for a wedding event, based on the number of expected guests. Each full table will seat 10 wedding guests.\n\nCollect one integer input and assign it to the variable guests. Using integer division, calculate the total number of tables that will be filled. The variable tableSize has been declared and initialized and the variables guests and tablesFilled have been declared in the template code.\n\nOutput the number of tables filled, ending with a newline.",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\npublic class LabProgram {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      int tableSize = 10, guests, tablesFilled;\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![
                tc("340 guests", "340\n", "Tables filled: 34\n"),
                tc("349 guests", "349\n", "Tables filled: 34\n"),
            ],
        ),
        lab(
            "lab04",
            "20.4",
            "4 Scanner*",
            "20.4 Practice Lab 4 — Name, Age, Salary",
            "Scanner & String parsing",
            "Write a program that takes a full name, age, and salary as inputs on separate lines. Output a formatted message containing the inputs, ending with a newline. Ensure your program output matches the example formatting below and works for a variety of input values.\n\nExample:\nInput:\nPat Ford\n35\n60,000\n\nOutput:\nPat Ford is 35 and makes $60,000.",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\npublic class LabProgram {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![
                tc(
                    "Pat Ford",
                    "Pat Ford\n35\n60,000\n",
                    "Pat Ford is 35 and makes $60,000.\n",
                ),
                tc(
                    "Ada Lovelace",
                    "Ada Lovelace\n28\n125,000\n",
                    "Ada Lovelace is 28 and makes $125,000.\n",
                ),
            ],
        ),
        lab(
            "lab05",
            "20.5",
            "5 Div3",
            "20.5 Practice Lab 5 — Divisible by 3",
            "Control flow & arrays",
            "A number is divisible by 3 if the sum of its digits is divisible by 3. Write a program that collects three integer inputs representing the place values of a three-digit number. Determine whether the sum of the digits is divisible by 3. If any integer entered is a negative value, output:\nInvalid input!\n\nOtherwise output:\n<num> is divisible by 3!\nor\n<num> is not divisible by 3!",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\npublic class LabProgram {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![
                tc("1 5 3", "1\n5\n3\n", "153 is divisible by 3!\n"),
                tc("1 0 4", "1\n0\n4\n", "104 is not divisible by 3!\n"),
                tc("1 -5 3", "1\n-5\n3\n", "Invalid input!\n"),
            ],
        ),
        lab(
            "lab06",
            "20.6",
            "6 Split*",
            "20.6 Practice Lab 6 — Name Formatting",
            "Scanner & String parsing",
            "Write a program that collects a full name as one string input.\n\nIf a middle name is provided, format and output:\nlastInitial., firstName middleInitial.\n\nIf no middle name was provided, format and output:\nlastInitial., firstName",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\npublic class LabProgram {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![
                tc("3 parts", "Pat Silly Doe\n", "D., Pat S.\n"),
                tc("2 parts", "Julia Clark\n", "C., Julia\n"),
            ],
        ),
        lab(
            "lab07",
            "20.7",
            "7 Loop*",
            "20.7 Practice Lab 7 — Sentinel Min & Sum",
            "Control flow & arrays",
            "Write a program that collects any number of non-negative integer inputs and calculates the sum of the values. A negative integer should end the input collection and is not part of the sum.\n\nOutput the smallest non-negative value and the sum of the non-negative input values, ending with a newline.",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\npublic class LabProgram {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![
                tc(
                    "15 20 0 3 -1",
                    "15\n20\n0\n3\n-1\n",
                    "Smallest: 0\nSum: 38\n",
                ),
                tc("9 4 12 -5", "9\n4\n12\n-5\n", "Smallest: 4\nSum: 25\n"),
            ],
        ),
        lab(
            "lab08",
            "20.8",
            "8 Array",
            "20.8 Practice Lab 8 — Double Array & Average",
            "Control flow & arrays",
            "Write a program that creates an array to hold three values of type double. Collect the three double values as input and store them in the array. Then calculate the average value of the array.\n\nOutput the array values and calculated average value, ending with a newline.",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\npublic class LabProgram {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![
                tc(
                    "10.0 10.5 11.0",
                    "10.0\n10.5\n11.0\n",
                    "Array items: 10.0, 10.5, 11.0\nAverage: 10.5\n",
                ),
                tc(
                    "2.0 4.0 6.0",
                    "2.0\n4.0\n6.0\n",
                    "Array items: 2.0, 4.0, 6.0\nAverage: 4.0\n",
                ),
            ],
        ),
        lab(
            "lab09",
            "20.9",
            "9 Random*",
            "20.9 Practice Lab 9 — Static Method & Random",
            "Static methods & Random",
            "Define a method named showResults with one parameter referencing a Random object rand. Generate a random integer of 0 or 1 using rand. If 1, return true; if 0, return false.\n\nIn main(), collect one integer input (> 0) and use a loop to call showResults(rand) that many times, outputting each returned boolean on its own line.",
            "LabProgram",
            vec![f(
                "LabProgram.java",
                true,
                "import java.util.Scanner;\nimport java.util.Random;\npublic class LabProgram {\n   /* Define your method here */\n   \n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      Random rand = new Random(2); // Seed used in develop mode\n      /* Type your code here. */\n      \n   }\n}\n",
            )],
            vec![tc("3 calls (seed 2)", "3\n", "true\nfalse\ntrue\n")],
        ),
        lab(
            "lab10",
            "20.10",
            "10 Objects",
            "20.10 Practice Lab 10 — CustomerAge",
            "Classes, encapsulation & helpers",
            "An existing class Customer has been provided in Customer.java. Write a program in main() of CustomerAge.java to accept one string and one integer for each of two customers, set them on customer1 and customer2 using setName() and setAge(), determine which customer is older using getAge(), and call printInfo() on the older customer.",
            "CustomerAge",
            vec![
                f(
                    "CustomerAge.java",
                    true,
                    "import java.util.Scanner;\npublic class CustomerAge {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      Customer customer1 = new Customer();\n      Customer customer2 = new Customer();\n      \n      // TODO: Declare name and age variables (String, int)\n      \n      // TODO: Read and set customer 1\n      \n      // TODO: Read and set customer 2\n      \n      System.out.println(\"Customer that is older:\");\n      \n      // TODO: Determine older customer (getAge()) and output info (printInfo())\n      \n   }\n}\n",
                ),
                f(
                    "Customer.java",
                    false,
                    "public class Customer {\n   private String name;\n   private int age;\n   public void setName(String name) { this.name = name; }\n   public void setAge(int age) { this.age = age; }\n   public String getName() { return name; }\n   public int getAge() { return age; }\n   public void printInfo() {\n      System.out.println(\"Name: \" + name);\n      System.out.println(\"Age: \" + age);\n   }\n}\n",
                ),
            ],
            vec![
                tc(
                    "Jane 25 vs John 29",
                    "Jane\n25\nJohn\n29\n",
                    "Customer that is older:\nName: John\nAge: 29\n",
                ),
                tc(
                    "Sam 42 vs Mia 31",
                    "Sam\n42\nMia\n31\n",
                    "Customer that is older:\nName: Sam\nAge: 42\n",
                ),
            ],
        ),
        lab(
            "lab11",
            "20.11",
            "11 Encap*",
            "20.11 Practice Lab 11 — Debt Class",
            "Classes, encapsulation & helpers",
            "Write code in Debt.java with:\n- debtRatio: private field of type double\n- calculateDR: private void calculateDR(double totalDebt, double totalAssets) that computes totalDebt / totalAssets and assigns it to debtRatio\n- getDR: public accessor returning debtRatio\n- setDR: public mutator taking (double totalDebt, double totalAssets) and calling calculateDR",
            "DebtMeasure",
            vec![
                f(
                    "Debt.java",
                    true,
                    "public class Debt {\n   // TODO: Declare private field debtRatio\n   \n   // TODO: Define private helper method calculateDR(double totalDebt, double totalAssets)\n   \n   // TODO: Define public accessor getDR()\n   \n   // TODO: Define public mutator setDR(double totalDebt, double totalAssets)\n   \n}\n",
                ),
                f(
                    "DebtMeasure.java",
                    false,
                    "import java.util.Scanner;\npublic class DebtMeasure {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      Debt debt1 = new Debt();\n      double totalDebt = scnr.nextDouble();\n      double totalAssets = scnr.nextDouble();\n      debt1.setDR(totalDebt, totalAssets);\n      System.out.printf(\"The Company's total debt is in the amount of $%,.2f, and total assets are in the amount of $%,.2f, which gives a debt ratio of %.2f.\\n\", totalDebt, totalAssets, debt1.getDR());\n   }\n}\n",
                ),
            ],
            vec![tc(
                "250000 / 300000",
                "250000\n300000\n",
                "The Company's total debt is in the amount of $250,000.00, and total assets are in the amount of $300,000.00, which gives a debt ratio of 0.83.\n",
            )],
        ),
        lab(
            "lab12",
            "20.12",
            "12 Ctor*",
            "20.12 Practice Lab 12 — Pet Constructors",
            "Constructors & overloading",
            "Write code in Pet.java with:\n- Private fields: name (String), type (String), age (int)\n- No-arg constructor: assigns \"unknown\" to name, \"unknown\" to type, 0 to age\n- Overloaded constructor: (String name, String type, int age)\n- Mutators: setName, setType, setAge\n- Accessors: getName, getType, getAge",
            "PetInfo",
            vec![
                f(
                    "Pet.java",
                    true,
                    "public class Pet {\n   // TODO: Declare private fields\n   \n   // TODO: Define no-arg constructor\n   \n   // TODO: Define overloaded constructor\n   \n   // TODO: Define getter (accessor) and setter (mutator) methods\n   \n}\n",
                ),
                f(
                    "PetInfo.java",
                    false,
                    "import java.util.Scanner;\npublic class PetInfo {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      Pet pet1 = new Pet();\n      Pet pet2 = new Pet(scnr.next(), scnr.next(), scnr.nextInt());\n      Pet pet3 = new Pet();\n      pet3.setName(scnr.next());\n      pet3.setType(scnr.next());\n      pet3.setAge(scnr.nextInt());\n      for (Pet p : new Pet[]{pet1, pet2, pet3}) {\n         System.out.println(\"Name: \" + p.getName());\n         System.out.println(\"Type: \" + p.getType());\n         System.out.println(\"Age: \" + p.getAge() + \"\\n\");\n      }\n   }\n}\n",
                ),
            ],
            vec![tc(
                "Default + Max + Leo",
                "Max\nBulldog\n3\nLeo\nBoston-Terrier\n6\n",
                "Name: unknown\nType: unknown\nAge: 0\n\nName: Max\nType: Bulldog\nAge: 3\n\nName: Leo\nType: Boston-Terrier\nAge: 6\n\n",
            )],
        ),
        lab(
            "lab13",
            "20.13",
            "13 Inherit*",
            "20.13 Practice Lab 13 — Duck Inheritance",
            "Inheritance & ArrayList<T>",
            "MallardDuck and RubberDuck extend Duck. Define an overridden method getBehavior() in each:\n- In MallardDuck.java: returns \"flies\"\n- In RubberDuck.java: returns \"squeaks\"",
            "DuckInfo",
            vec![
                f(
                    "MallardDuck.java",
                    true,
                    "public class MallardDuck extends Duck {\n   // TODO: Override getBehavior() to return \"flies\"\n   \n}\n",
                ),
                f(
                    "RubberDuck.java",
                    true,
                    "public class RubberDuck extends Duck {\n   // TODO: Override getBehavior() to return \"squeaks\"\n   \n}\n",
                ),
                f(
                    "Duck.java",
                    false,
                    "public abstract class Duck {\n   private String type;\n   private String name;\n   public void setType(String type) { this.type = type; }\n   public void setName(String name) { this.name = name; }\n   public String getType() { return type; }\n   public String getName() { return name; }\n   public abstract String getBehavior();\n}\n",
                ),
                f(
                    "DuckInfo.java",
                    false,
                    "import java.util.Scanner;\npublic class DuckInfo {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      String type = scnr.next(), name = scnr.next();\n      System.out.println(\"Duck Information:\");\n      MallardDuck md = new MallardDuck();\n      md.setType(type); md.setName(name);\n      System.out.println(md.getName() + \" the \" + md.getType() + \" duck \" + md.getBehavior() + \"!\");\n      type = scnr.next(); name = scnr.next();\n      RubberDuck rd = new RubberDuck();\n      rd.setType(type); rd.setName(name);\n      System.out.println(rd.getName() + \" the \" + rd.getType() + \" duck \" + rd.getBehavior() + \"!\");\n   }\n}\n",
                ),
            ],
            vec![tc(
                "Mallard Austin + Rubber Squeaker",
                "Mallard Austin\nRubber Squeaker\n",
                "Duck Information:\nAustin the Mallard duck flies!\nSqueaker the Rubber duck squeaks!\n",
            )],
        ),
        lab(
            "lab14",
            "20.14",
            "14 List*",
            "20.14 Practice Lab 14 — Customer ArrayList<Grocery>",
            "Inheritance & ArrayList<T>",
            "Write code in Customer.java to:\n- Create a Grocery ArrayList\n- Define public ArrayList<Grocery> getGroceryList() returning the ArrayList\n- Define public void addGrocery(Grocery grocery) adding grocery to the ArrayList",
            "CustomerInfo",
            vec![
                f(
                    "Customer.java",
                    true,
                    "import java.util.ArrayList;\npublic class Customer {\n   // TODO: Declare Grocery ArrayList\n   \n   // TODO: Define getGroceryList()\n   \n   // TODO: Define addGrocery(Grocery grocery)\n   \n}\n",
                ),
                f(
                    "Grocery.java",
                    false,
                    "public class Grocery {\n   private String item;\n   private double price;\n   private int quantity;\n   public Grocery(String item, double price, int quantity) {\n      this.item = item; this.price = price; this.quantity = quantity;\n   }\n   public String getItem() { return item; }\n   public double getPrice() { return price; }\n   public int getQuantity() { return quantity; }\n}\n",
                ),
                f(
                    "CustomerInfo.java",
                    false,
                    "import java.util.Scanner;\nimport java.util.ArrayList;\npublic class CustomerInfo {\n   public static void main(String[] args) {\n      Scanner scnr = new Scanner(System.in);\n      String name = scnr.next(), sentinel = \"y\";\n      double total = 0;\n      Customer customer1 = new Customer();\n      do {\n         String item = scnr.next();\n         double price = scnr.nextDouble();\n         int quantity = scnr.nextInt();\n         customer1.addGrocery(new Grocery(item, price, quantity));\n         sentinel = scnr.next();\n      } while (sentinel.equals(\"y\"));\n      System.out.println(name + \" has the following items:\\n\");\n      for (Grocery g : customer1.getGroceryList()) {\n         System.out.println(\"Item: \" + g.getItem());\n         System.out.println(\"Price: \" + g.getPrice());\n         System.out.println(\"Quantity: \" + g.getQuantity() + \"\\n\");\n         total += g.getPrice();\n      }\n      System.out.println(\"Total: \" + total);\n   }\n}\n",
                ),
            ],
            vec![tc(
                "John Eggs + Oatmeal",
                "John\nEggs\n5.99\n12\ny\nOatmeal\n8.99\n1\nn\n",
                "John has the following items:\n\nItem: Eggs\nPrice: 5.99\nQuantity: 12\n\nItem: Oatmeal\nPrice: 8.99\nQuantity: 1\n\nTotal: 14.98\n",
            )],
        ),
    ]
}

/// Seed high-yield exam-calibrated FSRS flashcards for D286 if the course has no cards yet.
/// Safe to call on every startup — does nothing once cards exist.
pub fn seed_cards_if_empty(store: &Store) -> Result<(), String> {
    let Some(d286) = store.get_course_by_code("D286")? else {
        return Ok(());
    };
    if !store.cards_empty_for_course(d286.id)? {
        return Ok(());
    }

    let c = |slug: &str,
             skill: &str,
             card_kind: &str,
             front: &str,
             back: &str,
             hint: &str,
             source: &str| UpsertCardInput {
        course_code: "D286".into(),
        slug: Some(slug.into()),
        skill: Some(skill.into()),
        card_kind: Some(card_kind.into()),
        front_md: front.into(),
        back_md: back.into(),
        hint_md: Some(hint.into()),
        tags: Some(vec!["d286".into(), "oa-high-yield".into()]),
        source_item_slug: if source.is_empty() {
            None
        } else {
            Some(source.into())
        },
    };

    let deck = vec![
        // 1. Scanner & String parsing
        c(
            "d286-scanner-newline",
            "Scanner & String parsing",
            "code_predict",
            "Input:\n```\n42\nAda Lovelace\n```\nCode:\n```java\nint age = scnr.nextInt();\nString name = scnr.nextLine();\nSystem.out.println(\"[\" + name + \"]\");\n```\nWhat does this print?",
            "`[]` (an empty string).\n\n`nextInt()` stops right before the `\\n` after `42`. The following `nextLine()` consumes that leftover newline immediately. Fix: insert a dummy `scnr.nextLine();` after `nextInt()`.",
            "Does nextInt() consume the trailing newline?",
            "lab04",
        ),
        c(
            "d286-int-div-cast",
            "Scanner & String parsing",
            "code_predict",
            "What does this print?\n```java\nint a = 5, b = 2;\nSystem.out.println(a / b);\nSystem.out.println((double)(a / b));\nSystem.out.println((double) a / b);\n```",
            "`2`\n`2.0`\n`2.5`\n\nIn `(double)(a / b)`, integer division happens *first* (`5 / 2 -> 2`), then casts to `2.0`. Casting one operand first (`(double) a / b`) promotes the division to floating-point.",
            "Watch operator precedence around the cast.",
            "lab03",
        ),
        c(
            "d286-printf-format",
            "Scanner & String parsing",
            "cloze",
            "To print `double price = 9.5;` as `$9.50` followed by a newline using `printf`, write:\n`System.out.printf(\"{{c1::$%.2f%n::currency, 2 decimals, newline}}\", price);`",
            "`$%.2f%n` (or `$%.2f\\n`).\n\n`%.2f` formats a floating-point number to exactly 2 decimal places (rounding half-up). `%n` emits the platform newline.",
            "f = floating point, .2 = 2 decimal places.",
            "lab02",
        ),
        c(
            "d286-string-equals-sub",
            "Scanner & String parsing",
            "code_predict",
            "What does this print?\n```java\nString s = \"Computer\";\nString t = new String(\"Computer\");\nSystem.out.println(s == t);\nSystem.out.println(s.equals(t));\nSystem.out.println(s.substring(0, 4));\n```",
            "`false`\n`true`\n`Comp`\n\n`==` compares object *references* (different heap objects), `.equals()` compares characters, and `substring(start, end)` is `[start, end)` — `end` is exclusive.",
            "Reference equality vs value equality; substring end index is exclusive.",
            "lab06",
        ),
        // 2. Control flow & arrays
        c(
            "d286-length-vs-size",
            "Control flow & arrays",
            "cloze",
            "Java length syntax across the three core types:\n- Array: `arr.{{c1::length::field, no parens}}`\n- String: `str.{{c2::length()::method}}`\n- ArrayList: `list.{{c3::size()::method}}`",
            "- Array: `arr.length` (public final field, NO parentheses)\n- String: `str.length()` (method)\n- ArrayList: `list.size()` (method)\n\nMixing these up is one of the top compile errors on the D286 OA.",
            "Arrays use a field; Strings and ArrayLists use methods.",
            "lab08",
        ),
        c(
            "d286-sentinel-priming",
            "Control flow & arrays",
            "feynman",
            "Explain *why* a sentinel loop (`while (val >= 0)`) uses a **priming read before the loop** and reads the next value at the **bottom** of the loop body instead of the top.",
            "Reading before the loop lets the `while` condition test the first value before processing it (so an immediate `-1` produces 0 iterations instead of corrupting the sum/min/max). Reading the next value at the *bottom* guarantees the sentinel itself is tested by the `while` condition before being added or counted.",
            "Trace what happens to `sum` or `min` if the very first input is `-1`.",
            "lab07",
        ),
        c(
            "d286-array-defaults",
            "Control flow & arrays",
            "code_predict",
            "What happens when this runs?\n```java\nint[] nums = new int[3];\nnums[0] = 7;\nSystem.out.println(nums[1]);\nSystem.out.println(nums[3]);\n```",
            "Prints `0`, then throws `ArrayIndexOutOfBoundsException`.\n\nNew `int[]` elements default to `0` (`false` for `boolean`, `null` for object references). Valid indices for length `3` are `0, 1, 2` (`nums.length - 1`).",
            "Valid indices are 0 through length - 1.",
            "lab08",
        ),
        c(
            "d286-min-max-init",
            "Control flow & arrays",
            "recall",
            "When finding the **minimum** or **maximum** of arbitrary integers (which might all be negative), what should you initialize `minVal` / `maxVal` to — and why is `0` a bug?",
            "Initialize to the **first input / first element** (`arr[0]`), or `Integer.MAX_VALUE` (for min) / `Integer.MIN_VALUE` (for max).\n\nInitializing `maxVal = 0` fails when every input is negative (returns `0` instead of the largest negative number); `minVal = 0` fails when every input is positive.",
            "Test your initialization mentally against `[-10, -5, -2]`.",
            "lab07",
        ),
        // 3. Static methods & Random
        c(
            "d286-random-bound",
            "Static methods & Random",
            "code_predict",
            "What range of integers does each call produce?\n1. `rand.nextInt(2)`\n2. `rand.nextInt(6) + 1`\n3. `rand.nextInt(11) + 10`",
            "1. `0` or `1` (2 possible values: `[0, 2)`)\n2. `1` through `6` inclusive\n3. `10` through `20` inclusive\n\nGeneral formula for `[low, high]` inclusive: `rand.nextInt(high - low + 1) + low`.",
            "nextInt(n) returns 0 to n - 1.",
            "lab09",
        ),
        c(
            "d286-static-from-main",
            "Static methods & Random",
            "feynman",
            "In `LabProgram`, `main` is `public static void main(String[] args)`. Why does calling `showResults(rand)` directly from `main` fail to compile if `showResults` is missing the `static` keyword?",
            "A `static` method belongs to the *class*, not any specific object instance, so it has no `this` reference. An instance (non-static) method requires an object (`new LabProgram().showResults(rand)`) to run against. Marking `showResults` as `static` lets `main` call it directly on the class.",
            "Think about whether `this` exists inside `main`.",
            "lab09",
        ),
        c(
            "d286-pass-by-value",
            "Static methods & Random",
            "code_predict",
            "What does this print?\n```java\nstatic void tweak(int x, int[] a) {\n   x = 99;\n   a[0] = 99;\n}\n// in main:\nint n = 5;\nint[] arr = {1, 2};\ntweak(n, arr);\nSystem.out.println(n + \" \" + arr[0]);\n```",
            "`5 99`\n\nJava is always pass-by-value. `n` copies the int `5`, so reassigning `x` does not affect `n`. `arr` copies the *reference* to the same heap array, so mutating `a[0]` mutates the caller's array.",
            "Primitives copy values; object/array parameters copy the reference.",
            "lab09",
        ),
        c(
            "d286-method-sig-cloze",
            "Static methods & Random",
            "cloze",
            "Complete the method header for `showResults` taking a `Random` parameter and returning a boolean, callable directly from `main()`:\n`public {{c1::static}} {{c2::boolean}} showResults({{c3::Random rand}})`",
            "`public static boolean showResults(Random rand)`\n\n`static` so `main` can call it without an instance; `boolean` return type; `Random rand` parameter.",
            "Modifier + return type + parameter type.",
            "lab09",
        ),
        // 4. Classes, encapsulation & helpers
        c(
            "d286-this-shadowing",
            "Classes, encapsulation & helpers",
            "code_predict",
            "Spot the bug — what does `new Pet().setName(\"Rex\")` followed by `getName()` return?\n```java\npublic class Pet {\n   private String name;\n   public void setName(String name) {\n      name = name;\n   }\n   public String getName() { return name; }\n}\n```",
            "`null`.\n\nThe parameter `name` shadows the field `name`, so `name = name;` assigns the parameter to itself and leaves the field `null`. Fix: `this.name = name;`.",
            "Which variable does `name` refer to inside `setName`?",
            "lab10",
        ),
        c(
            "d286-encapsulation-why",
            "Classes, encapsulation & helpers",
            "feynman",
            "Why does Java OOP make fields `private` and expose `public` getters/setters instead of making fields `public`?",
            "Encapsulation lets the class enforce invariants and validation in one place (e.g., rejecting negative prices or keeping derived fields consistent) and change internal representation later without breaking calling code.",
            "Think about validation and changing internal data representation.",
            "lab10",
        ),
        c(
            "d286-encap-cloze",
            "Classes, encapsulation & helpers",
            "cloze",
            "In a class `Debt`, keep fields hidden with `{{c1::private}}`, write a mutator returning `{{c2::void}}`, and an accessor returning the field's type (e.g., `public double getDR()`).",
            "`private` for fields; `void` for setters/mutators; the field's type for getters/accessors.",
            "Access modifier for fields + setter return type.",
            "lab10",
        ),
        c(
            "d286-helper-return-vs-print",
            "Classes, encapsulation & helpers",
            "recall",
            "In zyBooks/D286 OOP labs, how do you tell whether a class method should **return** a value vs **print** directly to `System.out`?",
            "Check the driver (`main`) and method signature:\n- If the driver does `System.out.println(obj.getX())` or assigns the call to a variable, the method must **return** the value (non-`void`) and NOT print.\n- If the driver calls `obj.printInfo();` as a standalone statement, the method is `void` and prints.",
            "Always read the read-only driver file first.",
            "lab11",
        ),
        // 5. Constructors & overloading
        c(
            "d286-default-ctor-gone",
            "Constructors & overloading",
            "code_predict",
            "Does `new Customer()` compile?\n```java\npublic class Customer {\n   private String name;\n   public Customer(String name) {\n      this.name = name;\n   }\n}\n```",
            "**No — compile error.**\n\nJava only synthesizes the implicit no-arg default constructor if you define **zero** constructors. Once you add `Customer(String)`, you must explicitly write `public Customer() { ... }` if callers need `new Customer()`.",
            "When does Java stop auto-generating the default constructor?",
            "lab12",
        ),
        c(
            "d286-ctor-rules-cloze",
            "Constructors & overloading",
            "cloze",
            "A Java constructor must have the {{c1::exact same name as the class}} and {{c2::no return type (not even void)}}.",
            "Exact class name + NO return type.\n\nIf you accidentally write `public void MyClass()`, Java treats it as an ordinary method named `MyClass`, NOT a constructor!",
            "What happens if you put `void` on a constructor?",
            "lab12",
        ),
        c(
            "d286-overloading-rules",
            "Constructors & overloading",
            "recall",
            "What makes two methods in the same class valid **overloads**, and can two methods differ *only* by return type?",
            "Valid overloads share the same name and differ in their **parameter list** (number of parameters, parameter types, or type order).\n\n**No** — differing *only* by return type (`int foo()` vs `double foo()`) is a compile error because the compiler cannot tell which one to call from `foo();`.",
            "Think about how the compiler picks a method at the call site.",
            "lab12",
        ),
        c(
            "d286-this-chaining",
            "Constructors & overloading",
            "code_predict",
            "What is wrong with this constructor?\n```java\npublic Box() {\n   System.out.println(\"init\");\n   this(1, 1);\n}\n```",
            "**Compile error:** `call to this must be first statement in constructor`.\n\nBoth `this(...)` (constructor chaining) and `super(...)` (parent constructor call) must be the very first line of a constructor.",
            "Where must `this(...)` or `super(...)` appear?",
            "lab12",
        ),
        // 6. Inheritance & ArrayList<T>
        c(
            "d286-super-override",
            "Inheritance & ArrayList<T>",
            "code_predict",
            "What does this print?\n```java\nclass Duck {\n   String getBehavior() { return \"swims\"; }\n}\nclass RubberDuck extends Duck {\n   @Override\n   String getBehavior() { return \"squeaks\"; }\n}\n// in main:\nDuck d = new RubberDuck();\nSystem.out.println(d.getBehavior());\n```",
            "`squeaks`\n\nJava uses **dynamic dispatch** (runtime polymorphism): even though the variable's declared type is `Duck`, the runtime object is a `RubberDuck`, so the overridden `RubberDuck.getBehavior()` runs.",
            "Declared type vs actual runtime object type.",
            "lab13",
        ),
        c(
            "d286-arraylist-wrappers",
            "Inheritance & ArrayList<T>",
            "cloze",
            "Java generics cannot hold primitives, so use wrapper classes:\n`ArrayList<{{c1::Integer}}> nums = new ArrayList<>();`\nAdd an item with `nums.{{c2::add(42)}}`, read index 0 with `nums.{{c3::get(0)}}`, and get count with `nums.{{c4::size()}}`.",
            "`ArrayList<Integer>`, `.add(42)`, `.get(0)`, `.size()`.\n\nCommon wrappers: `int -> Integer`, `double -> Double`, `char -> Character`, `boolean -> Boolean`. Remember `import java.util.ArrayList;`.",
            "Generics require reference types; ArrayList uses methods, not [] or .length.",
            "lab14",
        ),
        c(
            "d286-arraylist-remove-trap",
            "Inheritance & ArrayList<T>",
            "code_predict",
            "What does this print?\n```java\nArrayList<Integer> list = new ArrayList<>();\nlist.add(10);\nlist.add(20);\nlist.add(1);\nlist.remove(1);\nSystem.out.println(list);\n```",
            "`[10, 1]`\n\n`remove(1)` matches the `remove(int index)` overload and deletes index `1` (`20`), NOT the value `1`! To remove the value `1`, pass `list.remove(Integer.valueOf(1))`.",
            "ArrayList has two remove overloads: remove(int index) and remove(Object o).",
            "lab14",
        ),
        c(
            "d286-overload-vs-override",
            "Inheritance & ArrayList<T>",
            "feynman",
            "Explain the difference between **method overloading** and **method overriding** — including *where* each happens, signature rules, and *when* Java decides which method runs.",
            "- **Overloading:** Same class (or subclass), same name, **different parameter list**; resolved at **compile time** based on argument types.\n- **Overriding:** Subclass redefines a superclass method with the **exact same signature** (name + parameter types); resolved at **runtime** (dynamic dispatch) based on the actual object type.",
            "Compare: same/different params, same class vs subclass, compile-time vs runtime.",
            "lab13",
        ),
    ];

    for card in deck {
        store.upsert_card(&card)?;
    }
    Ok(())
}
